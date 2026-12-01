//! Welcome screen and cross-platform application shell hosting the 52px
//! titlebar, 4-Shelf Territory Map, docked 440px inline Code Proof sheet,
//! live Find search modal, and Rex-style Themes popover.

use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use gpui::{
    div, hsla, point, px, relative, rgb, rgba, svg, AnimationExt, AnyElement, App, AppContext,
    BorrowAppContext, BoxShadow, ClickEvent, ClipboardItem, Context, Entity, ExternalPaths,
    FocusHandle, FontWeight, InteractiveElement, IntoElement, KeyDownEvent, MouseButton,
    ParentElement, PathPromptOptions, Pixels, Point, Render, SharedString,
    StatefulInteractiveElement, Styled, Subscription, Window,
};
use und_core::layout_territory::TerritoryCard;
use und_core::overview::Overview;
use und_core::store::Store;
use und_core::view::GraphIndex;
use und_core::{scan_with_progress, ScanOptions, ScanProgress};

use crate::anim::{
    ease_out_anim, CameraTween, CAMERA_GLIDE_MS, PAGE_TRANSITION_MS, POPOVER_TRANSITION_MS,
    SHEET_TRANSITION_MS,
};
use crate::assets::{FONT_MONO_FAMILY, FONT_UI_FAMILY, UND_MARK};
use crate::canvas::overview::{OverviewCanvas, StoryState};
use crate::canvas::stack::{
    render_stack_canvas, render_view_switch, StackActions, StackCanvasProps, StackClick,
    StackMarks, StackSettings, StackState,
};
use crate::canvas::territory::{
    render_territory_canvas, QuizCanvasOverlay, TerritoryCallbacks, TerritoryCanvasProps,
    RESPONSIVE_STACK_WIDTH,
};
use crate::platform;
use crate::state::{
    ActiveTab, CameraState, LabelMode, LaunchOverrides, ProjectState, RepoPreferencesStore,
};
use crate::theme::{RecentProject, ThemeMode, ThemeStore, ThemeTokens};
use crate::views::changes::{
    changes_titlebar_subtitle, load_recent_commits, render_changes_canvas, ChangesActions,
    ChangesCanvasProps,
};
use crate::views::code_sheet::{
    render_code_sheet, CachedCodeProof, CodeSheetActions, CodeSheetProps, NeighborListTab,
};
use crate::views::diff_sheet::{render_diff_sheet, DiffSheetActions, DiffSheetProps};
use crate::views::quiz_sheet::{
    quiz_titlebar_subtitle, render_quiz_sheet, QuizSheetActions, QuizSheetProps,
};
use crate::views::search_modal::{
    render_search_modal, search_project_files, SearchModalActions, SearchModalProps,
};
use crate::views::story_sheet::StorySheet;
use crate::views::themes_popover::ThemesPopover;
use crate::views::toolbar::{render_toolbar, ToolbarActions, ToolbarProps};
use crate::{
    CloseOverlay, OpenSearch, TabChanges, TabMap, TabQuiz, TabStory, ZoomFit, ZoomIn, ZoomOut,
};

/// Live progress state shown while scanning a folder on the background executor.
#[derive(Debug, Clone)]
struct ScanState {
    folder_name: String,
    stage_label: String,
    fraction: f32,
}

/// Output produced by the background scan task before initializing `ProjectState`.
struct ScannedBundle {
    root: PathBuf,
    name: String,
    index: Arc<GraphIndex>,
    overview: Overview,
    node_count: usize,
    edge_count: usize,
    elapsed_ms: u128,
}

/// Root GPUI view hosting the cross-platform titlebar, Welcome flow, Map tab
/// with Territory shelves and docked inline Code Proof, live Find modal, and
/// Themes popover.
pub struct ShellWindow {
    themes_popover: Entity<ThemesPopover>,
    themes_open: bool,
    themes_closing: bool,
    themes_close_gen: u64,
    projects_open: bool,
    projects_closing: bool,
    projects_open_gen: u64,
    projects_close_gen: u64,
    search_closing: bool,
    search_close_gen: u64,
    hovered_card_id: Option<String>,
    scanning: Option<ScanState>,
    error_message: Option<String>,
    project: Option<ProjectState>,
    story_state: Option<Entity<StoryState>>,
    story_canvas: Option<Entity<OverviewCanvas>>,
    story_sheet: Option<Entity<StorySheet>>,
    _story_sub: Option<Subscription>,
    cached_proof: Option<CachedCodeProof>,
    expanded_neighbors: Option<NeighborListTab>,
    show_full_file: bool,
    drag_last_pos: Option<Point<Pixels>>,
    drag_moved: bool,
    prev_tab: ActiveTab,
    tab_change_gen: u64,
    themes_open_gen: u64,
    search_open_gen: u64,
    sheet_anim_gen: u64,
    visual_camera: CameraState,
    last_target_camera: CameraState,
    camera_tween: Option<CameraTween>,
    root_focus: FocusHandle,
    search_focus: FocusHandle,
    launch_overrides: LaunchOverrides,
    /// The Stack: the 3D picture of the Map tab.
    stack: StackState,
    /// `true` when the Map tab shows the flat shelves instead of the Stack.
    map_flat: bool,
    _appearance_sub: Subscription,
}

impl ShellWindow {
    pub fn new(
        initial_path: Option<PathBuf>,
        open_themes_on_start: bool,
        launch_overrides: LaunchOverrides,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let appearance_sub = window.observe_window_appearance(|window, cx| {
            cx.update_global::<ThemeStore, _>(|store, _| {
                store.sync_system_appearance(window.appearance());
            });
            cx.refresh_windows();
        });

        let themes_popover = cx.new(|_| ThemesPopover::new());
        let root_focus = cx.focus_handle();
        let search_focus = cx.focus_handle();
        window.focus(&root_focus);

        let mut this = Self {
            themes_popover,
            themes_open: open_themes_on_start,
            themes_closing: false,
            themes_close_gen: 0,
            projects_open: false,
            projects_closing: false,
            projects_open_gen: 0,
            projects_close_gen: 0,
            search_closing: false,
            search_close_gen: 0,
            hovered_card_id: None,
            scanning: None,
            error_message: None,
            project: None,
            story_state: None,
            story_canvas: None,
            story_sheet: None,
            _story_sub: None,
            cached_proof: None,
            expanded_neighbors: None,
            show_full_file: false,
            drag_last_pos: None,
            drag_moved: false,
            prev_tab: ActiveTab::Map,
            tab_change_gen: 0,
            themes_open_gen: 0,
            search_open_gen: 0,
            sheet_anim_gen: 0,
            visual_camera: CameraState::default(),
            last_target_camera: CameraState::default(),
            camera_tween: None,
            root_focus,
            search_focus,
            launch_overrides,
            stack: StackState::new(StackSettings::from_env()),
            map_flat: false,
            _appearance_sub: appearance_sub,
        };

        if let Some(path) = initial_path {
            this.start_scan(path, cx);
        }
        this
    }

    pub fn prompt_open_folder(&mut self, cx: &mut Context<Self>) {
        if self.scanning.is_some() {
            return;
        }
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Choose a project folder".into()),
        });

        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = receiver.await else {
                return;
            };
            let Some(folder) = paths.into_iter().next() else {
                return;
            };
            let _ = this.update(cx, |view, cx| {
                view.start_scan(folder, cx);
            });
        })
        .detach();
    }

    pub fn toggle_themes(&mut self, cx: &mut Context<Self>) {
        if self.themes_open && !self.themes_closing {
            self.close_themes(cx);
            return;
        }
        self.themes_open = true;
        self.themes_closing = false;
        self.themes_open_gen = self.themes_open_gen.wrapping_add(1);
        self.projects_open = false;
        self.projects_closing = false;
        if let Some(proj) = self.project.as_mut() {
            proj.search_open = false;
            self.search_closing = false;
        }
        cx.notify();
    }

    pub fn close_themes(&mut self, cx: &mut Context<Self>) {
        if !self.themes_open || self.themes_closing {
            return;
        }
        self.themes_closing = true;
        self.themes_close_gen = self.themes_close_gen.wrapping_add(1);
        let gen = self.themes_close_gen;
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(145))
                .await;
            let _ = this.update(cx, |view, cx| {
                if view.themes_closing && view.themes_close_gen == gen {
                    view.themes_open = false;
                    view.themes_closing = false;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub fn toggle_projects(&mut self, cx: &mut Context<Self>) {
        if self.project.is_none() {
            return;
        }
        if self.projects_open && !self.projects_closing {
            self.close_projects(cx);
            return;
        }
        self.projects_open = true;
        self.projects_closing = false;
        self.projects_open_gen = self.projects_open_gen.wrapping_add(1);
        self.themes_open = false;
        self.themes_closing = false;
        if let Some(proj) = self.project.as_mut() {
            proj.search_open = false;
            self.search_closing = false;
        }
        cx.notify();
    }

    pub fn close_projects(&mut self, cx: &mut Context<Self>) {
        if !self.projects_open || self.projects_closing {
            return;
        }
        self.projects_closing = true;
        self.projects_close_gen = self.projects_close_gen.wrapping_add(1);
        let gen = self.projects_close_gen;
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(145))
                .await;
            let _ = this.update(cx, |view, cx| {
                if view.projects_closing && view.projects_close_gen == gen {
                    view.projects_open = false;
                    view.projects_closing = false;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub fn open_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(proj) = self.project.as_mut() else {
            return;
        };
        self.themes_open = false;
        self.themes_closing = false;
        self.projects_open = false;
        self.projects_closing = false;
        self.search_closing = false;
        self.search_open_gen = self.search_open_gen.wrapping_add(1);
        proj.search_open = true;
        proj.search_query.clear();
        proj.search_selected_idx = 0;
        window.focus(&self.search_focus);
        cx.notify();
    }

    pub fn close_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let is_open = self.project.as_ref().is_some_and(|p| p.search_open);
        if !is_open || self.search_closing {
            return;
        }
        self.search_closing = true;
        self.search_close_gen = self.search_close_gen.wrapping_add(1);
        let gen = self.search_close_gen;
        window.focus(&self.root_focus);
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(145))
                .await;
            let _ = this.update(cx, |view, cx| {
                if view.search_closing && view.search_close_gen == gen {
                    if let Some(proj) = view.project.as_mut() {
                        proj.search_open = false;
                    }
                    view.search_closing = false;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn handle_search_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = event.keystroke.key.as_str();
        match key {
            "escape" => {
                self.close_search(window, cx);
                return;
            }
            "up" => {
                if let Some(proj) = self.project.as_mut() {
                    proj.search_selected_idx = proj.search_selected_idx.saturating_sub(1);
                    cx.notify();
                }
                return;
            }
            "down" => {
                if let Some(proj) = self.project.as_mut() {
                    let count = search_project_files(&proj.index, &proj.search_query, 12).len();
                    if count > 0 {
                        proj.search_selected_idx = (proj.search_selected_idx + 1).min(count - 1);
                        cx.notify();
                    }
                }
                return;
            }
            "enter" => {
                let target = self.project.as_ref().and_then(|proj| {
                    let hits = search_project_files(&proj.index, &proj.search_query, 12);
                    hits.get(proj.search_selected_idx)
                        .or_else(|| hits.first())
                        .map(|h| h.file_id.clone())
                });
                if let Some(file_id) = target {
                    self.jump_to_file(file_id, window, cx);
                }
                return;
            }
            "backspace" => {
                if let Some(proj) = self.project.as_mut() {
                    proj.search_query.pop();
                    proj.search_selected_idx = 0;
                    cx.notify();
                }
                return;
            }
            _ => {}
        }

        if event.keystroke.modifiers.platform || event.keystroke.modifiers.control {
            return;
        }
        if let Some(ref ch) = event.keystroke.key_char {
            if !ch.is_empty() && ch.chars().all(|c| !c.is_control()) {
                if let Some(proj) = self.project.as_mut() {
                    proj.search_query.push_str(ch);
                    proj.search_selected_idx = 0;
                    cx.notify();
                }
            }
        }
    }

    pub fn start_scan(&mut self, raw_path: PathBuf, cx: &mut Context<Self>) {
        if self.scanning.is_some() {
            return;
        }
        let folder = if raw_path.is_file() {
            raw_path.parent().map(Path::to_path_buf).unwrap_or(raw_path)
        } else {
            raw_path
        };

        let folder_name = folder_display_name(&folder);
        self.error_message = None;
        self.scanning = Some(ScanState {
            folder_name: folder_name.clone(),
            stage_label: "Finding files in folder".to_string(),
            fraction: 0.05,
        });
        cx.notify();

        let shared_progress: Arc<Mutex<Option<ScanProgress>>> = Arc::new(Mutex::new(None));
        let progress_writer = Arc::clone(&shared_progress);
        let bg_folder = folder.clone();

        let scan_task = cx.background_executor().spawn(async move {
            let options = ScanOptions {
                root: bg_folder.clone(),
                db_path: None,
                force: false,
            };
            let report = scan_with_progress(&options, &move |update| {
                if let Ok(mut guard) = progress_writer.lock() {
                    *guard = Some(update);
                }
            })?;
            let store = Store::open(&report.db_path)?;
            let graph = store.load_graph()?;
            let index = Arc::new(GraphIndex::new(graph));
            let overview = index.overview();
            let canonical_root = bg_folder.canonicalize().unwrap_or(bg_folder);
            Ok::<ScannedBundle, anyhow::Error>(ScannedBundle {
                name: folder_display_name(&canonical_root),
                root: canonical_root,
                index,
                overview,
                node_count: report.nodes,
                edge_count: report.edges,
                elapsed_ms: report.elapsed.as_millis(),
            })
        });

        let progress_reader = Arc::clone(&shared_progress);
        let poller = cx.spawn(async move |this, cx| loop {
            cx.background_executor()
                .timer(Duration::from_millis(32))
                .await;
            let latest = progress_reader.lock().ok().and_then(|guard| *guard);
            let keep_going = this
                .update(cx, |view, cx| {
                    let Some(scan) = view.scanning.as_mut() else {
                        return false;
                    };
                    if let Some(update) = latest {
                        let (label, frac) = format_scan_progress(update);
                        scan.stage_label = label;
                        scan.fraction = frac;
                        cx.notify();
                    }
                    true
                })
                .unwrap_or(false);
            if !keep_going {
                break;
            }
        });

        cx.spawn(async move |this, cx| {
            let result = scan_task.await;
            drop(poller);
            let _ = this.update(cx, |view, cx| {
                view.scanning = None;
                match result {
                    Ok(bundle) => {
                        let recent = RecentProject {
                            path: bundle.root.clone(),
                            name: bundle.name.clone(),
                            summary: bundle.overview.summary.clone(),
                            file_count: bundle.overview.files,
                            code_file_count: bundle.overview.code_files,
                        };
                        cx.update_global::<ThemeStore, _>(|store, _| {
                            store.record_recent_project(recent);
                        });
                        let mut prefs = RepoPreferencesStore::load();
                        let overrides = std::mem::take(&mut view.launch_overrides);
                        let state = ProjectState::new(
                            bundle.root,
                            bundle.name,
                            bundle.index,
                            bundle.overview,
                            bundle.node_count,
                            bundle.edge_count,
                            bundle.elapsed_ms,
                            &mut prefs,
                            &overrides,
                        );
                        view.attach_story_views(&state, cx);
                        view.cached_proof = None;
                        view.expanded_neighbors = None;
                        view.show_full_file = false;
                        let initial_tab = state.active_tab;
                        view.prev_tab = initial_tab;
                        view.tab_change_gen = view.tab_change_gen.wrapping_add(1);
                        view.visual_camera = state.camera;
                        view.last_target_camera = state.camera;
                        view.camera_tween = None;
                        view.project = Some(state);
                        view.refresh_cached_proof();
                        if initial_tab == ActiveTab::Quiz {
                            view.ensure_quiz_ready();
                        } else if initial_tab == ActiveTab::Changes {
                            view.refresh_changes(None, cx);
                        }
                    }
                    Err(err) => {
                        view.error_message = Some(format!("Could not read project: {err}"));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn attach_story_views(&mut self, project: &ProjectState, cx: &mut Context<Self>) {
        let mut initial_state = StoryState::from_project(
            &project.name,
            &project.index,
            &project.overview,
            project.elapsed_ms,
        );
        if let Ok(step_str) = std::env::var("UND_STORY_STEP") {
            if let Ok(step_num) = step_str.trim().parse::<usize>() {
                if step_num >= 1 {
                    initial_state.go_to_step(step_num.saturating_sub(1));
                }
            }
        }
        if std::env::var("UND_STORY_ZOOMED_AWAY")
            .ok()
            .is_some_and(|v| matches!(v.trim(), "1" | "true" | "TRUE"))
        {
            initial_state.apply_demo_zoom_away();
        }

        let story = cx.new(|_| initial_state);
        let story_sub = cx.observe(&story, |_, _, cx| cx.notify());

        let shell_for_part = cx.entity().downgrade();
        let on_open_part = Rc::new(
            move |part_id: String, part_name: String, window: &mut Window, cx: &mut App| {
                let _ = shell_for_part.update(cx, |this, cx| {
                    let old_tab = this
                        .project
                        .as_ref()
                        .map(|p| p.active_tab)
                        .unwrap_or(ActiveTab::Story);
                    if let Some(proj) = this.project.as_mut() {
                        if proj.index.view(&part_id).is_some() {
                            proj.navigate_to_view(part_id.clone(), None);
                        } else {
                            proj.set_tab(ActiveTab::Map);
                        }
                        proj.notice_message = Some(format!("Focused {part_name} on Map"));
                    }
                    if old_tab != ActiveTab::Map {
                        this.prev_tab = old_tab;
                        this.tab_change_gen = this.tab_change_gen.wrapping_add(1);
                    }
                    this.refresh_cached_proof();
                    window.focus(&this.root_focus);
                    cx.notify();
                });
            },
        );

        let shell_for_canvas_file = cx.entity().downgrade();
        let on_canvas_file = Rc::new(move |file_id: String, window: &mut Window, cx: &mut App| {
            let _ = shell_for_canvas_file.update(cx, |this, cx| {
                this.jump_to_file(file_id.clone(), window, cx);
            });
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

        let story_canvas = cx.new(|cx| {
            OverviewCanvas::new(story.clone(), Some(on_open_part), Some(on_canvas_file), cx)
        });
        let story_sheet = cx.new(|cx| {
            StorySheet::new(story.clone(), Some(on_jump_to_map), Some(on_sheet_file), cx)
        });

        self.story_state = Some(story);
        self.story_canvas = Some(story_canvas);
        self.story_sheet = Some(story_sheet);
        self._story_sub = Some(story_sub);
    }

    fn return_to_welcome(&mut self, cx: &mut Context<Self>) {
        self.project = None;
        self.story_state = None;
        self.story_canvas = None;
        self.story_sheet = None;
        self._story_sub = None;
        self.cached_proof = None;
        self.expanded_neighbors = None;
        self.show_full_file = false;
        self.error_message = None;
        cx.notify();
    }

    fn refresh_cached_proof(&mut self) {
        let Some(proj) = &self.project else {
            self.cached_proof = None;
            return;
        };
        let Some(selected) = proj.selected_file_id.as_deref() else {
            self.cached_proof = None;
            return;
        };
        if self
            .cached_proof
            .as_ref()
            .is_some_and(|c| c.file_id == selected)
        {
            return;
        }
        self.cached_proof = Some(CachedCodeProof::load(&proj.root, &proj.index, selected));
        self.expanded_neighbors = None;
        self.show_full_file = false;
    }

    fn activate_territory_card(&mut self, card: TerritoryCard, cx: &mut Context<Self>) {
        let Some(proj) = self.project.as_mut() else {
            return;
        };
        let prev_sel = proj.selected_file_id.clone();
        proj.activate_card(&card);
        proj.notice_message = None;
        if proj.selected_file_id != prev_sel {
            self.sheet_anim_gen = self.sheet_anim_gen.wrapping_add(1);
        }
        self.refresh_cached_proof();
        cx.notify();
    }

    fn jump_to_file(&mut self, file_id: String, window: &mut Window, cx: &mut Context<Self>) {
        let old_tab = self
            .project
            .as_ref()
            .map(|p| p.active_tab)
            .unwrap_or(ActiveTab::Map);
        let prev_sel = self
            .project
            .as_ref()
            .and_then(|p| p.selected_file_id.clone());
        if let Some(proj) = self.project.as_mut() {
            proj.search_open = false;
            proj.jump_to_file(&file_id);
            proj.notice_message = None;
        }
        if old_tab != ActiveTab::Map {
            self.prev_tab = old_tab;
            self.tab_change_gen = self.tab_change_gen.wrapping_add(1);
        }
        if prev_sel.as_deref() != Some(file_id.as_str()) {
            self.sheet_anim_gen = self.sheet_anim_gen.wrapping_add(1);
        }
        self.refresh_cached_proof();
        window.focus(&self.root_focus);
        cx.notify();
    }

    fn open_project_file(&mut self, relative_path: &str, line: u32, cx: &mut Context<Self>) {
        let Some(proj) = self.project.as_mut() else {
            return;
        };
        let full_path = proj.root.join(relative_path);
        let pref = cx.global::<ThemeStore>().settings.editor;
        match platform::open_in_editor(&full_path, Some(line.max(1)), pref) {
            Ok(cmd) => {
                proj.notice_message = Some(format!(
                    "Opened {}:{} in {}",
                    relative_path,
                    line.max(1),
                    cmd.editor_label
                ));
            }
            Err(err) => {
                proj.notice_message = Some(format!("Could not open editor: {err}"));
            }
        }
        cx.notify();
    }

    fn ensure_quiz_ready(&mut self) {
        let Some(proj) = self.project.as_mut() else {
            return;
        };
        let was_initialized = proj.quiz.initialized;
        proj.quiz.ensure_started(&proj.index, &proj.root);
        if !was_initialized && !proj.quiz.questions.is_empty() {
            let target_step = std::env::var("UND_QUIZ_STEP")
                .ok()
                .and_then(|v| v.trim().parse::<usize>().ok())
                .filter(|&n| n >= 1)
                .map(|n| n - 1);
            if let Some(step) = target_step {
                let capped = step.min(proj.quiz.questions.len().saturating_sub(1));
                for _ in 0..capped {
                    if let Some(ans) = proj.quiz.current_question().map(|q| q.answer) {
                        proj.quiz.answer_choice(&proj.index, ans);
                        proj.quiz.next_question(&proj.index);
                    }
                }
            }
            if std::env::var("UND_QUIZ_AUTO_ANSWER")
                .ok()
                .is_some_and(|v| matches!(v.trim(), "1" | "true" | "TRUE"))
            {
                if let Some(ans) = proj.quiz.current_question().map(|q| q.answer) {
                    proj.quiz.answer_choice(&proj.index, ans);
                }
            }
        }
    }

    fn refresh_changes(&mut self, since_override: Option<String>, cx: &mut Context<Self>) {
        let Some(proj) = self.project.as_mut() else {
            return;
        };
        if let Some(since) = since_override {
            proj.changes.since = since;
        }
        proj.changes.commit_picker_open = false;
        proj.changes.copied_notice = None;
        proj.changes.loading = true;

        let root = proj.root.clone();
        let since = proj.changes.since.clone();
        let index = Arc::clone(&proj.index);
        cx.notify();

        let task = cx.background_executor().spawn(async move {
            let commits = load_recent_commits(&root);
            let changes = und_core::impact::changes_since(&root, &since)?;
            let impact = index.impact(&since, &changes);
            Ok::<_, anyhow::Error>((impact, commits))
        });

        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |view, cx| {
                if let Some(proj) = view.project.as_mut() {
                    match result {
                        Ok((impact, commits)) => {
                            proj.changes.apply_impact(impact, commits);
                        }
                        Err(err) => {
                            proj.changes.apply_error(err.to_string());
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn select_tab(&mut self, tab: ActiveTab, cx: &mut Context<Self>) {
        let old_tab = self
            .project
            .as_ref()
            .map(|p| p.active_tab)
            .unwrap_or(self.prev_tab);
        let needs_quiz_init = tab == ActiveTab::Quiz
            && self
                .project
                .as_ref()
                .is_some_and(|proj| !proj.quiz.initialized);
        let needs_changes_load = tab == ActiveTab::Changes
            && self
                .project
                .as_ref()
                .is_some_and(|proj| !proj.changes.loaded && !proj.changes.loading);

        if old_tab != tab {
            self.prev_tab = old_tab;
            self.tab_change_gen = self.tab_change_gen.wrapping_add(1);
        }
        if let Some(proj) = self.project.as_mut() {
            proj.set_tab(tab);
        }
        if needs_quiz_init {
            self.ensure_quiz_ready();
        }
        if needs_changes_load {
            self.refresh_changes(None, cx);
        }
        cx.notify();
    }

    fn step_territory_camera(
        &mut self,
        target: CameraState,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> CameraState {
        if self.drag_last_pos.is_some() {
            self.visual_camera = target;
            self.last_target_camera = target;
            self.camera_tween = None;
            return target;
        }
        let now = Instant::now();
        if target != self.last_target_camera {
            self.last_target_camera = target;
            self.camera_tween = Some(CameraTween::start(
                (
                    self.visual_camera.zoom,
                    self.visual_camera.pan_x,
                    self.visual_camera.pan_y,
                ),
                (target.zoom, target.pan_x, target.pan_y),
                CAMERA_GLIDE_MS,
                now,
            ));
        }
        if let Some(tween) = self.camera_tween {
            let ((zoom, pan_x, pan_y), active) = tween.sample(now);
            self.visual_camera = CameraState { zoom, pan_x, pan_y };
            if active {
                let handle = cx.entity().downgrade();
                window.on_next_frame(move |_, cx| {
                    let _ = handle.update(cx, |_, cx| cx.notify());
                });
            } else {
                self.camera_tween = None;
            }
        }
        self.visual_camera
    }

    fn handle_root_key_down(
        &mut self,
        event: &KeyDownEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.themes_open {
            return;
        }
        let Some(proj) = self.project.as_mut() else {
            return;
        };
        if proj.search_open || proj.active_tab != ActiveTab::Quiz {
            return;
        }
        if event.keystroke.modifiers.platform
            || event.keystroke.modifiers.control
            || event.keystroke.modifiers.alt
        {
            return;
        }

        let key = event.keystroke.key.as_str();
        if proj.quiz.is_current_answered() {
            if matches!(key, "enter" | "space") {
                proj.quiz.next_question(&proj.index);
                cx.notify();
            }
            return;
        }

        let picked = match key {
            "1" | "a" => Some(0),
            "2" | "b" => Some(1),
            "3" | "c" => Some(2),
            "4" | "d" => Some(3),
            _ => None,
        };
        if let Some(choice_idx) = picked {
            if proj.quiz.answer_choice(&proj.index, choice_idx) {
                cx.notify();
            }
        }
    }

    fn render_welcome(
        &self,
        theme: &ThemeTokens,
        recent_projects: &[RecentProject],
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let is_scanning = self.scanning.is_some();

        let progress_block = self.scanning.as_ref().map(|scan| {
            let pct = scan.fraction.clamp(0.04, 1.0);
            div()
                .w_full()
                .rounded(px(12.0))
                .bg(rgb(theme.surface_elevated))
                .border_1()
                .border_color(rgba(theme.border_subtle))
                .p(px(14.0))
                .flex()
                .flex_col()
                .gap(px(8.0))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .font_family(FONT_UI_FAMILY)
                                .text_size(px(13.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(theme.text_primary))
                                .child(format!("Opening {}", scan.folder_name)),
                        )
                        .child(
                            div()
                                .font_family(FONT_UI_FAMILY)
                                .text_size(px(12.0))
                                .text_color(rgb(theme.text_muted))
                                .child(scan.stage_label.clone()),
                        ),
                )
                .child(
                    div()
                        .w_full()
                        .h(px(4.0))
                        .rounded_full()
                        .bg(rgba(theme.border_subtle))
                        .overflow_hidden()
                        .child(
                            div()
                                .h_full()
                                .w(relative(pct))
                                .rounded_full()
                                .bg(rgb(theme.accent_outgoing)),
                        ),
                )
        });

        let error_block = self.error_message.as_ref().map(|msg| {
            div()
                .w_full()
                .rounded(px(11.0))
                .bg(rgb(theme.surface_elevated))
                .border_1()
                .border_color(rgb(theme.accent_danger))
                .px(px(14.0))
                .py(px(10.0))
                .font_family(FONT_UI_FAMILY)
                .text_size(px(12.5))
                .text_color(rgb(theme.accent_danger))
                .child(msg.clone())
        });

        let recent_section = (!recent_projects.is_empty()).then(|| {
            let rows = recent_projects
                .iter()
                .enumerate()
                .map(|(idx, proj)| {
                    let path = proj.path.clone();
                    let row_id = SharedString::from(format!("recent-project-{idx}"));
                    div()
                        .id(row_id)
                        .w_full()
                        .rounded(px(11.0))
                        .px(px(14.0))
                        .py(px(11.0))
                        .cursor_pointer()
                        .hover(|s| s.bg(rgb(theme.surface_elevated)))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.start_scan(path.clone(), cx);
                        }))
                        .flex()
                        .flex_col()
                        .gap(px(4.0))
                        .child(
                            div()
                                .flex()
                                .items_baseline()
                                .justify_between()
                                .gap(px(12.0))
                                .child(
                                    div()
                                        .font_family(FONT_UI_FAMILY)
                                        .text_size(px(13.5))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(theme.text_primary))
                                        .child(proj.name.clone()),
                                )
                                .child(
                                    div()
                                        .font_family(FONT_UI_FAMILY)
                                        .text_size(px(11.5))
                                        .text_color(rgb(theme.text_muted))
                                        .child(format_file_count(proj.file_count)),
                                ),
                        )
                        .child(
                            div()
                                .font_family(FONT_UI_FAMILY)
                                .text_size(px(12.5))
                                .text_color(rgb(theme.text_secondary))
                                .child(proj.summary.clone()),
                        )
                        .child(
                            div()
                                .font_family(FONT_MONO_FAMILY)
                                .text_size(px(11.0))
                                .text_color(rgb(theme.text_muted))
                                .child(abbreviate_path(&proj.path)),
                        )
                })
                .collect::<Vec<_>>();

            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(8.0))
                .child(
                    div()
                        .px(px(4.0))
                        .font_family(FONT_UI_FAMILY)
                        .text_size(px(12.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(theme.text_muted))
                        .child("Recent projects"),
                )
                .child(
                    div()
                        .w_full()
                        .rounded(px(14.0))
                        .bg(rgb(theme.surface_primary))
                        .border_1()
                        .border_color(rgba(theme.border_subtle))
                        .p(px(6.0))
                        .flex()
                        .flex_col()
                        .gap(px(2.0))
                        .children(rows),
                )
        });

        div()
            .flex_1()
            .w_full()
            .rounded_t(px(14.0))
            .bg(rgb(theme.canvas_bg))
            .border_t_1()
            .border_color(rgba(theme.border_subtle))
            .px(px(32.0))
            .py(px(40.0))
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .child(
                div()
                    .w_full()
                    .max_w(px(540.0))
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(22.0))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .items_center()
                            .gap(px(12.0))
                            .child(
                                div()
                                    .w(px(54.0))
                                    .h(px(54.0))
                                    .rounded(px(14.0))
                                    .bg(rgb(theme.surface_primary))
                                    .border_1()
                                    .border_color(rgba(theme.border_strong))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(
                                        svg()
                                            .path(UND_MARK)
                                            .w(px(26.0))
                                            .h(px(30.0))
                                            .text_color(rgb(theme.text_primary)),
                                    ),
                            )
                            .child(
                                div()
                                    .font_family(FONT_UI_FAMILY)
                                    .text_size(px(24.0))
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(rgb(theme.text_primary))
                                    .child("Understand your codebase"),
                            )
                            .child(
                                div()
                                    .font_family(FONT_UI_FAMILY)
                                    .text_size(px(13.5))
                                    .text_color(rgb(theme.text_secondary))
                                    .child(
                                        "Reads your files locally so every connection on the map is real.",
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .items_center()
                            .gap(px(10.0))
                            .w_full()
                            .child(
                                div()
                                    .id("open-project-folder-btn")
                                    .w(px(240.0))
                                    .h(px(42.0))
                                    .rounded(px(11.0))
                                    .bg(rgb(theme.primary_cta_bg))
                                    .border_1()
                                    .border_color(rgba(theme.border_strong))
                                    .cursor_pointer()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .font_family(FONT_UI_FAMILY)
                                    .text_size(px(13.5))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(theme.primary_cta_text))
                                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                        this.prompt_open_folder(cx);
                                    }))
                                    .child(if is_scanning {
                                        "Scanning project..."
                                    } else {
                                        "Open a project folder"
                                    }),
                            )
                            .child(
                                div()
                                    .font_family(FONT_UI_FAMILY)
                                    .text_size(px(12.0))
                                    .text_color(rgb(theme.text_muted))
                                    .child("Or drop any project folder into this window"),
                            ),
                    )
                    .children(progress_block)
                    .children(error_block)
                    .children(recent_section)
                    .child(
                        div()
                            .font_family(FONT_UI_FAMILY)
                            .text_size(px(11.5))
                            .text_color(rgb(theme.text_muted))
                            .child("The map is cached in .und inside the project folder."),
                    ),
            )
            .into_any_element()
    }

    fn render_map_workspace(
        &mut self,
        theme: &ThemeTokens,
        window_width: f32,
        visual_camera: CameraState,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.refresh_cached_proof();
        let Some(proj) = &self.project else {
            return div().into_any_element();
        };

        let weak_card = cx.weak_entity();
        let weak_hover_card = cx.weak_entity();
        let weak_clear = cx.weak_entity();
        let weak_neighbor = cx.weak_entity();
        let weak_mode = cx.weak_entity();
        let weak_zi = cx.weak_entity();
        let weak_zo = cx.weak_entity();
        let weak_fit = cx.weak_entity();
        let weak_pan = cx.weak_entity();
        let weak_wheel_zoom = cx.weak_entity();
        let weak_drag_start = cx.weak_entity();
        let weak_drag_move = cx.weak_entity();
        let weak_drag_end = cx.weak_entity();

        let territory_callbacks = TerritoryCallbacks {
            on_click_card: Rc::new(move |card, _window, cx| {
                let _ = weak_card.update(cx, |this, cx| {
                    this.hovered_card_id = None;
                    this.activate_territory_card(card.clone(), cx);
                });
            }),
            on_hover_card: Rc::new(move |card_id, _window, cx| {
                let _ = weak_hover_card.update(cx, |this, cx| {
                    if this.hovered_card_id != card_id {
                        this.hovered_card_id = card_id.clone();
                        cx.notify();
                    }
                });
            }),
            on_clear_selection: Rc::new(move |_window, cx| {
                let _ = weak_clear.update(cx, |this, cx| {
                    if this.drag_moved {
                        this.drag_moved = false;
                        return;
                    }
                    if let Some(proj) = this.project.as_mut() {
                        proj.clear_selection();
                    }
                    this.cached_proof = None;
                    this.expanded_neighbors = None;
                    cx.notify();
                });
            }),
            on_select_neighbor_part: Rc::new(move |view_id, _window, cx| {
                let _ = weak_neighbor.update(cx, |this, cx| {
                    if let Some(proj) = this.project.as_mut() {
                        proj.navigate_to_view(view_id.clone(), None);
                    }
                    this.cached_proof = None;
                    this.expanded_neighbors = None;
                    cx.notify();
                });
            }),
            on_toggle_label_mode: Rc::new(move |mode: LabelMode, _window, cx| {
                let _ = weak_mode.update(cx, |this, cx| {
                    if let Some(proj) = this.project.as_mut() {
                        proj.set_label_mode(mode);
                        cx.notify();
                    }
                });
            }),
            on_zoom_in: Rc::new(move |_window, cx| {
                let _ = weak_zi.update(cx, |this, cx| {
                    if let Some(proj) = this.project.as_mut() {
                        proj.camera.zoom_in();
                        cx.notify();
                    }
                });
            }),
            on_zoom_out: Rc::new(move |_window, cx| {
                let _ = weak_zo.update(cx, |this, cx| {
                    if let Some(proj) = this.project.as_mut() {
                        proj.camera.zoom_out();
                        cx.notify();
                    }
                });
            }),
            on_fit_camera: Rc::new(move |_window, cx| {
                let _ = weak_fit.update(cx, |this, cx| {
                    if let Some(proj) = this.project.as_mut() {
                        proj.camera.reset_fit();
                        cx.notify();
                    }
                });
            }),
            on_pan_delta: Rc::new(move |dx, dy, _window, cx| {
                let _ = weak_pan.update(cx, |this, cx| {
                    if let Some(proj) = this.project.as_mut() {
                        proj.camera.pan_by(dx, dy);
                        cx.notify();
                    }
                });
            }),
            on_wheel_zoom: Rc::new(move |step, _window, cx| {
                let _ = weak_wheel_zoom.update(cx, |this, cx| {
                    if let Some(proj) = this.project.as_mut() {
                        proj.camera.set_zoom(proj.camera.zoom + step);
                        cx.notify();
                    }
                });
            }),
            on_drag_start: Rc::new(move |pos, _window, cx| {
                let _ = weak_drag_start.update(cx, |this, _| {
                    this.drag_last_pos = Some(pos);
                    this.drag_moved = false;
                });
            }),
            on_drag_move: Rc::new(move |pos, _window, cx| {
                let _ = weak_drag_move.update(cx, |this, cx| {
                    if let Some(prev) = this.drag_last_pos {
                        let dx = f32::from(pos.x - prev.x);
                        let dy = f32::from(pos.y - prev.y);
                        if dx.abs() + dy.abs() > 2.0 {
                            this.drag_moved = true;
                            if let Some(proj) = this.project.as_mut() {
                                proj.camera.pan_by(dx, dy);
                            }
                            this.drag_last_pos = Some(pos);
                            cx.notify();
                        }
                    }
                });
            }),
            on_drag_end: Rc::new(move |_window, cx| {
                let _ = weak_drag_end.update(cx, |this, _| {
                    this.drag_last_pos = None;
                });
            }),
        };

        let weak_switch = cx.weak_entity();
        let view_switch = render_view_switch(
            self.map_flat,
            theme,
            Rc::new(move |flat, _window, cx| {
                let _ = weak_switch.update(cx, |this, cx| {
                    this.map_flat = flat;
                    cx.notify();
                });
            }),
        );
        let picture = if self.map_flat {
            render_territory_canvas(
                TerritoryCanvasProps {
                    index: &proj.index,
                    overview: &proj.overview,
                    active_view_id: &proj.active_view_id,
                    selected_file_id: proj.selected_file_id.as_deref(),
                    hovered_card_id: self.hovered_card_id.as_deref(),
                    hovered_target_id: proj.hovered_proof_target_id.as_deref(),
                    label_mode: proj.label_mode,
                    camera: visual_camera,
                    theme,
                    window_width,
                    quiz_overlay: None,
                },
                territory_callbacks,
            )
        } else {
            stack_map_element(&mut self.stack, proj, theme, cx.weak_entity(), window)
        };
        let territory_el = div()
            .relative()
            .flex()
            .flex_1()
            .min_w_0()
            .h_full()
            .child(picture)
            .child(view_switch);

        let code_sheet_el = proj
            .selected_file_id
            .as_deref()
            .and_then(|id| proj.index.node_detail(id))
            .and_then(|detail| {
                let proof = self.cached_proof.as_ref()?;
                let weak_close = cx.weak_entity();
                let weak_jump = cx.weak_entity();
                let weak_open = cx.weak_entity();
                let weak_quiz = cx.weak_entity();
                let weak_copy = cx.weak_entity();
                let weak_neighbors = cx.weak_entity();
                let weak_full = cx.weak_entity();
                let weak_hover = cx.weak_entity();

                Some(render_code_sheet(
                    CodeSheetProps {
                        index: &proj.index,
                        active_view_id: &proj.active_view_id,
                        detail: &detail,
                        proof,
                        expanded_neighbors: self.expanded_neighbors,
                        show_full_file: self.show_full_file,
                        copied_notice: proj.notice_message.as_deref(),
                        theme,
                    },
                    CodeSheetActions {
                        on_close: Rc::new(move |_window, cx| {
                            let _ = weak_close.update(cx, |this, cx| {
                                if let Some(proj) = this.project.as_mut() {
                                    proj.clear_selection();
                                }
                                this.cached_proof = None;
                                this.expanded_neighbors = None;
                                cx.notify();
                            });
                        }),
                        on_jump_to_file: Rc::new(move |file_id, window, cx| {
                            let _ = weak_jump.update(cx, |this, cx| {
                                this.jump_to_file(file_id.clone(), window, cx);
                            });
                        }),
                        on_open_in_editor: Rc::new(move |rel_path, line, _window, cx| {
                            let _ = weak_open.update(cx, |this, cx| {
                                this.open_project_file(&rel_path, line, cx);
                            });
                        }),
                        on_practice_quiz: Rc::new(move |_window, cx| {
                            let _ = weak_quiz.update(cx, |this, cx| {
                                this.select_tab(ActiveTab::Quiz, cx);
                            });
                        }),
                        on_copy_summary: Rc::new(move |text, _window, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
                            let _ = weak_copy.update(cx, |this, cx| {
                                if let Some(proj) = this.project.as_mut() {
                                    proj.notice_message =
                                        Some("Copied plain-English summary".to_string());
                                    cx.notify();
                                }
                            });
                        }),
                        on_toggle_neighbor_list: Rc::new(move |tab, _window, cx| {
                            let _ = weak_neighbors.update(cx, |this, cx| {
                                this.expanded_neighbors = if this.expanded_neighbors == Some(tab) {
                                    None
                                } else {
                                    Some(tab)
                                };
                                cx.notify();
                            });
                        }),
                        on_toggle_full_file: Rc::new(move |_window, cx| {
                            let _ = weak_full.update(cx, |this, cx| {
                                this.show_full_file = !this.show_full_file;
                                cx.notify();
                            });
                        }),
                        on_hover_target: Rc::new(move |target, _window, cx| {
                            let _ = weak_hover.update(cx, |this, cx| {
                                if let Some(proj) = this.project.as_mut() {
                                    if proj.hovered_proof_target_id != target {
                                        proj.hovered_proof_target_id = target.clone();
                                        cx.notify();
                                    }
                                }
                            });
                        }),
                    },
                ))
            });

        let sheet_gen = self.sheet_anim_gen;
        let code_sheet_animated = code_sheet_el.map(|sheet| {
            div()
                .w(px(440.0))
                .flex_shrink_0()
                .h_full()
                .overflow_hidden()
                .child(div().size_full().child(sheet).with_animation(
                    SharedString::from(format!("code-sheet-anim-{sheet_gen}")),
                    ease_out_anim(SHEET_TRANSITION_MS),
                    |el, t| el.opacity(0.2 + 0.8 * t).ml(px((1.0 - t) * 12.0)),
                ))
        });

        div()
            .flex_1()
            .w_full()
            .min_h_0()
            .overflow_hidden()
            .rounded_t(px(14.0))
            .bg(rgb(theme.canvas_bg))
            .border_t_1()
            .border_color(rgba(theme.border_subtle))
            .flex()
            .child(territory_el)
            .children(code_sheet_animated)
            .into_any_element()
    }

    /// A release of the mouse button over the Stack: the end of a drag,
    /// or a click that selects the file under it.
    fn stack_released(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        match self.stack.release(position) {
            StackClick::Drag => {}
            StackClick::Folder => cx.notify(),
            StackClick::Block(id) => {
                let Some(proj) = self.project.as_mut() else {
                    return;
                };
                let before = proj.selected_file_id.clone();
                proj.select_file(&id);
                proj.notice_message = None;
                if proj.selected_file_id != before {
                    self.sheet_anim_gen = self.sheet_anim_gen.wrapping_add(1);
                }
                self.refresh_cached_proof();
                cx.notify();
            }
            StackClick::Empty => {
                if let Some(proj) = self.project.as_mut() {
                    proj.clear_selection();
                }
                self.cached_proof = None;
                self.expanded_neighbors = None;
                cx.notify();
            }
        }
    }

    fn render_story_workspace(&self, theme: &ThemeTokens) -> AnyElement {
        if let (Some(canvas), Some(sheet)) = (&self.story_canvas, &self.story_sheet) {
            return div()
                .flex_1()
                .w_full()
                .min_h_0()
                .overflow_hidden()
                .rounded_t(px(14.0))
                .bg(rgb(theme.canvas_bg))
                .border_t_1()
                .border_color(rgba(theme.border_subtle))
                .flex()
                .child(canvas.clone())
                .child(sheet.clone())
                .into_any_element();
        }
        div().flex_1().bg(rgb(theme.canvas_bg)).into_any_element()
    }

    fn render_quiz_workspace(
        &mut self,
        theme: &ThemeTokens,
        window_width: f32,
        visual_camera: CameraState,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.ensure_quiz_ready();
        let Some(proj) = &self.project else {
            return div().into_any_element();
        };

        let quiz_view_id = proj.quiz.active_view_id(&proj.index, &proj.active_view_id);
        let overlay =
            (!proj.quiz.questions.is_empty() && !proj.quiz.finished).then(|| QuizCanvasOverlay {
                subject_id: proj.quiz.subject_id.clone(),
                choice_ids: proj.quiz.choice_ids.clone(),
                correct_id: proj.quiz.correct_id.clone(),
                wrong_id: proj.quiz.wrong_id.clone(),
            });

        let weak_card = cx.weak_entity();
        let weak_mode = cx.weak_entity();
        let weak_zi = cx.weak_entity();
        let weak_zo = cx.weak_entity();
        let weak_fit = cx.weak_entity();
        let weak_pan = cx.weak_entity();
        let weak_wheel_zoom = cx.weak_entity();
        let weak_drag_start = cx.weak_entity();
        let weak_drag_move = cx.weak_entity();
        let weak_drag_end = cx.weak_entity();

        let territory_callbacks = TerritoryCallbacks {
            on_click_card: Rc::new(move |card, _window, cx| {
                let _ = weak_card.update(cx, |this, cx| {
                    if let Some(proj) = this.project.as_mut() {
                        if proj.quiz.answer_by_file_id(&proj.index, &card.id) {
                            cx.notify();
                        }
                    }
                });
            }),
            on_hover_card: Rc::new(|_, _, _| {}),
            on_clear_selection: Rc::new(|_window, _cx| {}),
            on_select_neighbor_part: Rc::new(|_view_id, _window, _cx| {}),
            on_toggle_label_mode: Rc::new(move |mode: LabelMode, _window, cx| {
                let _ = weak_mode.update(cx, |this, cx| {
                    if let Some(proj) = this.project.as_mut() {
                        proj.set_label_mode(mode);
                        cx.notify();
                    }
                });
            }),
            on_zoom_in: Rc::new(move |_window, cx| {
                let _ = weak_zi.update(cx, |this, cx| {
                    if let Some(proj) = this.project.as_mut() {
                        proj.camera.zoom_in();
                        cx.notify();
                    }
                });
            }),
            on_zoom_out: Rc::new(move |_window, cx| {
                let _ = weak_zo.update(cx, |this, cx| {
                    if let Some(proj) = this.project.as_mut() {
                        proj.camera.zoom_out();
                        cx.notify();
                    }
                });
            }),
            on_fit_camera: Rc::new(move |_window, cx| {
                let _ = weak_fit.update(cx, |this, cx| {
                    if let Some(proj) = this.project.as_mut() {
                        proj.camera.reset_fit();
                        cx.notify();
                    }
                });
            }),
            on_pan_delta: Rc::new(move |dx, dy, _window, cx| {
                let _ = weak_pan.update(cx, |this, cx| {
                    if let Some(proj) = this.project.as_mut() {
                        proj.camera.pan_by(dx, dy);
                        cx.notify();
                    }
                });
            }),
            on_wheel_zoom: Rc::new(move |step, _window, cx| {
                let _ = weak_wheel_zoom.update(cx, |this, cx| {
                    if let Some(proj) = this.project.as_mut() {
                        proj.camera.set_zoom(proj.camera.zoom + step);
                        cx.notify();
                    }
                });
            }),
            on_drag_start: Rc::new(move |pos, _window, cx| {
                let _ = weak_drag_start.update(cx, |this, _| {
                    this.drag_last_pos = Some(pos);
                    this.drag_moved = false;
                });
            }),
            on_drag_move: Rc::new(move |pos, _window, cx| {
                let _ = weak_drag_move.update(cx, |this, cx| {
                    if let Some(prev) = this.drag_last_pos {
                        let dx = f32::from(pos.x - prev.x);
                        let dy = f32::from(pos.y - prev.y);
                        if dx.abs() + dy.abs() > 2.0 {
                            this.drag_moved = true;
                            if let Some(proj) = this.project.as_mut() {
                                proj.camera.pan_by(dx, dy);
                            }
                            this.drag_last_pos = Some(pos);
                            cx.notify();
                        }
                    }
                });
            }),
            on_drag_end: Rc::new(move |_window, cx| {
                let _ = weak_drag_end.update(cx, |this, _| {
                    this.drag_last_pos = None;
                });
            }),
        };

        let territory_el = render_territory_canvas(
            TerritoryCanvasProps {
                index: &proj.index,
                overview: &proj.overview,
                active_view_id: &quiz_view_id,
                selected_file_id: None,
                hovered_card_id: None,
                hovered_target_id: None,
                label_mode: proj.label_mode,
                camera: visual_camera,
                theme,
                window_width,
                quiz_overlay: overlay.as_ref(),
            },
            territory_callbacks,
        );

        let weak_pick = cx.weak_entity();
        let weak_next = cx.weak_entity();
        let weak_skip = cx.weak_entity();
        let weak_restart = cx.weak_entity();
        let weak_open = cx.weak_entity();
        let weak_back = cx.weak_entity();

        let quiz_sheet_el = render_quiz_sheet(
            QuizSheetProps {
                project_root: &proj.root,
                index: &proj.index,
                quiz: &proj.quiz,
                theme,
            },
            QuizSheetActions {
                on_pick_choice: Rc::new(move |choice_idx, _window, cx| {
                    let _ = weak_pick.update(cx, |this, cx| {
                        if let Some(proj) = this.project.as_mut() {
                            if proj.quiz.answer_choice(&proj.index, choice_idx) {
                                cx.notify();
                            }
                        }
                    });
                }),
                on_next: Rc::new(move |_window, cx| {
                    let _ = weak_next.update(cx, |this, cx| {
                        if let Some(proj) = this.project.as_mut() {
                            proj.quiz.next_question(&proj.index);
                            cx.notify();
                        }
                    });
                }),
                on_skip: Rc::new(move |_window, cx| {
                    let _ = weak_skip.update(cx, |this, cx| {
                        if let Some(proj) = this.project.as_mut() {
                            proj.quiz.skip_question(&proj.index);
                            cx.notify();
                        }
                    });
                }),
                on_restart: Rc::new(move |_window, cx| {
                    let _ = weak_restart.update(cx, |this, cx| {
                        if let Some(proj) = this.project.as_mut() {
                            proj.quiz.restart_fresh(&proj.index, &proj.root);
                            cx.notify();
                        }
                    });
                }),
                on_open_in_map: Rc::new(move |file_id, window, cx| {
                    let _ = weak_open.update(cx, |this, cx| {
                        this.jump_to_file(file_id.clone(), window, cx);
                    });
                }),
                on_back_to_map: Rc::new(move |_window, cx| {
                    let _ = weak_back.update(cx, |this, cx| {
                        this.select_tab(ActiveTab::Map, cx);
                    });
                }),
            },
        );

        div()
            .flex_1()
            .w_full()
            .min_h_0()
            .overflow_hidden()
            .rounded_t(px(14.0))
            .bg(rgb(theme.canvas_bg))
            .border_t_1()
            .border_color(rgba(theme.border_subtle))
            .flex()
            .child(territory_el)
            .child(quiz_sheet_el)
            .into_any_element()
    }

    fn render_changes_workspace(
        &mut self,
        theme: &ThemeTokens,
        window_width: f32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if self
            .project
            .as_ref()
            .is_some_and(|proj| !proj.changes.loaded && !proj.changes.loading)
        {
            self.refresh_changes(None, cx);
        }

        let Some(proj) = &self.project else {
            return div().into_any_element();
        };

        let weak_select = cx.weak_entity();
        let weak_inspect = cx.weak_entity();
        let weak_copy_test = cx.weak_entity();
        let weak_refresh = cx.weak_entity();
        let weak_picker = cx.weak_entity();
        let weak_commit = cx.weak_entity();
        let weak_back = cx.weak_entity();

        let changes_main = render_changes_canvas(
            ChangesCanvasProps {
                index: &proj.index,
                state: &proj.changes,
                theme,
                window_width,
            },
            ChangesActions {
                on_select_changed_file: Rc::new(move |path, _window, cx| {
                    let _ = weak_select.update(cx, |this, cx| {
                        let changed = this.project.as_ref().is_some_and(|p| {
                            p.changes.selected_file.as_deref() != Some(path.as_str())
                        });
                        if let Some(proj) = this.project.as_mut() {
                            proj.changes.selected_file = Some(path.clone());
                            proj.changes.copied_notice = None;
                        }
                        if changed {
                            this.sheet_anim_gen = this.sheet_anim_gen.wrapping_add(1);
                        }
                        cx.notify();
                    });
                }),
                on_inspect_link: Rc::new(move |file_id, window, cx| {
                    let _ = weak_inspect.update(cx, |this, cx| {
                        this.jump_to_file(file_id.clone(), window, cx);
                    });
                }),
                on_copy_test: Rc::new(move |cmd, _window, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(cmd.clone()));
                    let _ = weak_copy_test.update(cx, |this, cx| {
                        if let Some(proj) = this.project.as_mut() {
                            proj.changes.copied_notice = Some(format!("Copied: {cmd}"));
                            cx.notify();
                        }
                    });
                }),
                on_refresh: Rc::new(move |_window, cx| {
                    let _ = weak_refresh.update(cx, |this, cx| {
                        this.refresh_changes(None, cx);
                    });
                }),
                on_toggle_commit_picker: Rc::new(move |_window, cx| {
                    let _ = weak_picker.update(cx, |this, cx| {
                        if let Some(proj) = this.project.as_mut() {
                            proj.changes.commit_picker_open = !proj.changes.commit_picker_open;
                            cx.notify();
                        }
                    });
                }),
                on_select_commit: Rc::new(move |rev, _window, cx| {
                    let _ = weak_commit.update(cx, |this, cx| {
                        this.refresh_changes(Some(rev.clone()), cx);
                    });
                }),
                on_return_to_map: Rc::new(move |_window, cx| {
                    let _ = weak_back.update(cx, |this, cx| {
                        this.select_tab(ActiveTab::Map, cx);
                    });
                }),
            },
        );

        let diff_sheet_el = proj.changes.impact.as_ref().and_then(|impact| {
            let selected = proj
                .changes
                .selected_file
                .as_deref()
                .and_then(|sel| impact.changed.iter().find(|f| f.path == sel))
                .or_else(|| impact.changed.first())?;

            let weak_copy = cx.weak_entity();
            let weak_map = cx.weak_entity();
            let weak_open = cx.weak_entity();

            Some(render_diff_sheet(
                DiffSheetProps {
                    project_root: &proj.root,
                    index: &proj.index,
                    impact,
                    selected,
                    copied_notice: proj.changes.copied_notice.as_deref(),
                    theme,
                },
                DiffSheetActions {
                    on_copy_claude_note: Rc::new(move |note, _window, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(note.clone()));
                        let _ = weak_copy.update(cx, |this, cx| {
                            if let Some(proj) = this.project.as_mut() {
                                proj.changes.copied_notice =
                                    Some("Copied note for Claude".to_string());
                                cx.notify();
                            }
                        });
                    }),
                    on_show_on_map: Rc::new(move |file_id, window, cx| {
                        let _ = weak_map.update(cx, |this, cx| {
                            this.jump_to_file(file_id.clone(), window, cx);
                        });
                    }),
                    on_open_in_editor: Rc::new(move |rel_path, line, _window, cx| {
                        let _ = weak_open.update(cx, |this, cx| {
                            this.open_project_file(&rel_path, line, cx);
                        });
                    }),
                },
            ))
        });

        let sheet_gen = self.sheet_anim_gen;
        let diff_sheet_animated = diff_sheet_el.map(|sheet| {
            div()
                .w(px(440.0))
                .flex_shrink_0()
                .h_full()
                .overflow_hidden()
                .child(div().size_full().child(sheet).with_animation(
                    SharedString::from(format!("diff-sheet-anim-{sheet_gen}")),
                    ease_out_anim(SHEET_TRANSITION_MS),
                    |el, t| el.opacity(0.2 + 0.8 * t).ml(px((1.0 - t) * 12.0)),
                ))
        });

        div()
            .flex_1()
            .w_full()
            .min_h_0()
            .overflow_hidden()
            .rounded_t(px(14.0))
            .bg(rgb(theme.canvas_bg))
            .border_t_1()
            .border_color(rgba(theme.border_subtle))
            .flex()
            .child(changes_main)
            .children(diff_sheet_animated)
            .into_any_element()
    }
}

impl Render for ShellWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let store = cx.global::<ThemeStore>();
        let theme = store.active.clone();
        let use_glass = store.use_glass;
        let recent_projects = store.settings.recent_projects.clone();
        let window_width = f32::from(window.viewport_size().width);
        let compact_width = window_width < RESPONSIVE_STACK_WIDTH;

        // Build top 52px titlebar.
        let project_name = self.project.as_ref().map(|p| p.name.clone());
        let active_tab = self
            .project
            .as_ref()
            .map(|p| p.active_tab)
            .unwrap_or(ActiveTab::Map);
        let folder_subtitle = self.project.as_ref().map(|p| match active_tab {
            ActiveTab::Story => self
                .story_state
                .as_ref()
                .map(|story| {
                    let s = story.read(cx);
                    format!("Story: Step {} of {}", s.step_number(), s.total_steps())
                })
                .unwrap_or_else(|| p.active_folder_display()),
            ActiveTab::Quiz => {
                let quiz_view = p.quiz.active_view_id(&p.index, &p.active_view_id);
                quiz_titlebar_subtitle(&p.quiz, &p.folder_display_for_view(&quiz_view))
            }
            ActiveTab::Changes => changes_titlebar_subtitle(&p.changes.since),
            ActiveTab::Map => p.active_folder_display(),
        });
        let can_back = self.project.as_ref().is_some_and(ProjectState::can_go_back);
        let can_fwd = self
            .project
            .as_ref()
            .is_some_and(ProjectState::can_go_forward);
        let search_open = self.project.as_ref().is_some_and(|p| p.search_open);

        let weak_back = cx.weak_entity();
        let weak_fwd = cx.weak_entity();
        let weak_tab = cx.weak_entity();
        let weak_find = cx.weak_entity();
        let weak_projects = cx.weak_entity();
        let weak_themes = cx.weak_entity();

        let toolbar_el = render_toolbar(
            ToolbarProps {
                theme: &theme,
                project_name: project_name.as_deref(),
                folder_subtitle: folder_subtitle.as_deref(),
                active_tab,
                prev_tab: self.prev_tab,
                tab_change_gen: self.tab_change_gen,
                can_go_back: can_back,
                can_go_forward: can_fwd,
                themes_open: self.themes_open,
                search_open,
                compact_width,
            },
            ToolbarActions {
                on_back: Box::new(move |_window, cx| {
                    let _ = weak_back.update(cx, |this, cx| {
                        let old_tab = this
                            .project
                            .as_ref()
                            .map(|p| p.active_tab)
                            .unwrap_or(ActiveTab::Map);
                        let moved = this.project.as_mut().is_some_and(ProjectState::go_back);
                        if moved {
                            let new_tab = this
                                .project
                                .as_ref()
                                .map(|p| p.active_tab)
                                .unwrap_or(old_tab);
                            if new_tab != old_tab {
                                this.prev_tab = old_tab;
                                this.tab_change_gen = this.tab_change_gen.wrapping_add(1);
                            }
                            this.sheet_anim_gen = this.sheet_anim_gen.wrapping_add(1);
                            this.refresh_cached_proof();
                            cx.notify();
                        }
                    });
                }),
                on_forward: Box::new(move |_window, cx| {
                    let _ = weak_fwd.update(cx, |this, cx| {
                        let old_tab = this
                            .project
                            .as_ref()
                            .map(|p| p.active_tab)
                            .unwrap_or(ActiveTab::Map);
                        let moved = this.project.as_mut().is_some_and(ProjectState::go_forward);
                        if moved {
                            let new_tab = this
                                .project
                                .as_ref()
                                .map(|p| p.active_tab)
                                .unwrap_or(old_tab);
                            if new_tab != old_tab {
                                this.prev_tab = old_tab;
                                this.tab_change_gen = this.tab_change_gen.wrapping_add(1);
                            }
                            this.sheet_anim_gen = this.sheet_anim_gen.wrapping_add(1);
                            this.refresh_cached_proof();
                            cx.notify();
                        }
                    });
                }),
                on_select_tab: Box::new(move |tab, _window, cx| {
                    let _ = weak_tab.update(cx, |this, cx| {
                        this.select_tab(tab, cx);
                    });
                }),
                on_open_search: Box::new(move |window, cx| {
                    let _ = weak_find.update(cx, |this, cx| {
                        this.open_search(window, cx);
                    });
                }),
                on_open_projects: Box::new(move |_window, cx| {
                    let _ = weak_projects.update(cx, |this, cx| {
                        this.toggle_projects(cx);
                    });
                }),
                on_toggle_themes: Box::new(move |_window, cx| {
                    let _ = weak_themes.update(cx, |this, cx| {
                        this.toggle_themes(cx);
                    });
                }),
            },
        );

        let visual_camera = self
            .project
            .as_ref()
            .map(|p| p.camera)
            .map(|target| self.step_territory_camera(target, window, cx))
            .unwrap_or_default();

        let tab_gen = self.tab_change_gen;
        let body = if self.project.is_none() {
            self.render_welcome(&theme, &recent_projects, cx)
        } else {
            let workspace = match active_tab {
                ActiveTab::Map => {
                    self.render_map_workspace(&theme, window_width, visual_camera, window, cx)
                }
                ActiveTab::Story => self.render_story_workspace(&theme),
                ActiveTab::Quiz => {
                    self.render_quiz_workspace(&theme, window_width, visual_camera, cx)
                }
                ActiveTab::Changes => self.render_changes_workspace(&theme, window_width, cx),
            };
            div()
                .flex_1()
                .w_full()
                .min_h_0()
                .overflow_hidden()
                .flex()
                .flex_col()
                .child(
                    div()
                        .flex_1()
                        .w_full()
                        .min_h_0()
                        .flex()
                        .flex_col()
                        .child(workspace)
                        .with_animation(
                            SharedString::from(format!("tab-workspace-anim-{tab_gen}")),
                            ease_out_anim(PAGE_TRANSITION_MS),
                            |el, t| el.opacity(0.35 + 0.65 * t).pt(px((1.0 - t) * 4.0)),
                        ),
                )
                .into_any_element()
        };

        let mut root =
            div()
                .id("und-shell-root")
                .track_focus(&self.root_focus)
                .relative()
                .size_full()
                .bg(theme.window_surface(use_glass))
                .text_color(rgb(theme.text_primary))
                .font_family(FONT_UI_FAMILY)
                .flex()
                .flex_col()
                .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                    this.handle_root_key_down(event, window, cx);
                }))
                .on_action(cx.listener(|this, _: &OpenSearch, window, cx| {
                    this.open_search(window, cx);
                }))
                .on_action(cx.listener(|this, _: &CloseOverlay, window, cx| {
                    if this.themes_open && !this.themes_closing {
                        this.close_themes(cx);
                    } else if this.projects_open && !this.projects_closing {
                        this.close_projects(cx);
                    } else if this.project.as_ref().is_some_and(|p| p.search_open)
                        && !this.search_closing
                    {
                        this.close_search(window, cx);
                    } else if this.project.as_ref().is_some_and(|p| {
                        p.active_tab == ActiveTab::Map && p.selected_file_id.is_some()
                    }) {
                        if let Some(proj) = this.project.as_mut() {
                            proj.clear_selection();
                        }
                        this.cached_proof = None;
                        this.expanded_neighbors = None;
                        cx.notify();
                    }
                }))
                .on_action(cx.listener(|this, _: &TabMap, _, cx| {
                    if this.project.is_some() {
                        this.select_tab(ActiveTab::Map, cx);
                    }
                }))
                .on_action(cx.listener(|this, _: &TabStory, _, cx| {
                    if this.project.is_some() {
                        this.select_tab(ActiveTab::Story, cx);
                    }
                }))
                .on_action(cx.listener(|this, _: &TabQuiz, _, cx| {
                    if this.project.is_some() {
                        this.select_tab(ActiveTab::Quiz, cx);
                    }
                }))
                .on_action(cx.listener(|this, _: &TabChanges, _, cx| {
                    if this.project.is_some() {
                        this.select_tab(ActiveTab::Changes, cx);
                    }
                }))
                .on_action(cx.listener(|this, _: &ZoomIn, _, cx| {
                    let on_story = this
                        .project
                        .as_ref()
                        .is_some_and(|p| p.active_tab == ActiveTab::Story);
                    if on_story {
                        if let Some(story) = &this.story_state {
                            story.update(cx, |s, cx| {
                                s.zoom_by(0.15);
                                cx.notify();
                            });
                        }
                    } else if let Some(proj) = this.project.as_mut() {
                        if proj.active_tab == ActiveTab::Map && !this.map_flat {
                            this.stack.zoom_by(0.15, !platform::reduce_motion_enabled());
                        } else {
                            proj.camera.zoom_in();
                        }
                        cx.notify();
                    }
                }))
                .on_action(cx.listener(|this, _: &ZoomOut, _, cx| {
                    let on_story = this
                        .project
                        .as_ref()
                        .is_some_and(|p| p.active_tab == ActiveTab::Story);
                    if on_story {
                        if let Some(story) = &this.story_state {
                            story.update(cx, |s, cx| {
                                s.zoom_by(-0.15);
                                cx.notify();
                            });
                        }
                    } else if let Some(proj) = this.project.as_mut() {
                        if proj.active_tab == ActiveTab::Map && !this.map_flat {
                            this.stack
                                .zoom_by(-0.15, !platform::reduce_motion_enabled());
                        } else {
                            proj.camera.zoom_out();
                        }
                        cx.notify();
                    }
                }))
                .on_action(cx.listener(|this, _: &ZoomFit, _, cx| {
                    let on_story = this
                        .project
                        .as_ref()
                        .is_some_and(|p| p.active_tab == ActiveTab::Story);
                    if on_story {
                        if let Some(story) = &this.story_state {
                            story.update(cx, |s, cx| {
                                s.fit_canvas();
                                cx.notify();
                            });
                        }
                    } else if let Some(proj) = this.project.as_mut() {
                        if proj.active_tab == ActiveTab::Map && !this.map_flat {
                            this.stack.fit(!platform::reduce_motion_enabled());
                        } else {
                            proj.camera.reset_fit();
                        }
                        cx.notify();
                    }
                }))
                .on_drop(cx.listener(|this, paths: &ExternalPaths, _, cx| {
                    if let Some(first) = paths.paths().first() {
                        this.start_scan(first.clone(), cx);
                    }
                }))
                .child(toolbar_el)
                .child(body);

        // Live Find search modal overlay.
        if let Some(ref proj) = self.project {
            if proj.search_open {
                let matches = search_project_files(&proj.index, &proj.search_query, 12);
                let clamped_idx = proj
                    .search_selected_idx
                    .min(matches.len().saturating_sub(1));
                let weak_close = cx.weak_entity();
                let weak_select = cx.weak_entity();
                let weak_key = cx.weak_entity();

                root = root.child(render_search_modal(
                    SearchModalProps {
                        query: &proj.search_query,
                        matches: &matches,
                        selected_idx: clamped_idx,
                        open_gen: self.search_open_gen,
                        closing: self.search_closing,
                        close_gen: self.search_close_gen,
                        focus_handle: &self.search_focus,
                        theme: &theme,
                    },
                    SearchModalActions {
                        on_close: Rc::new(move |window, cx| {
                            let _ = weak_close.update(cx, |this, cx| {
                                this.close_search(window, cx);
                            });
                        }),
                        on_select_file: Rc::new(move |file_id, window, cx| {
                            let _ = weak_select.update(cx, |this, cx| {
                                this.jump_to_file(file_id.clone(), window, cx);
                            });
                        }),
                        on_key_down: Rc::new(move |event, window, cx| {
                            let _ = weak_key.update(cx, |this, cx| {
                                this.handle_search_key_down(event, window, cx);
                            });
                        }),
                    },
                ));
            }
        }

        // Sleek frosted Projects switcher popover so clicking Projects never discards
        // your open workspace by accident.
        if self.projects_open {
            let closing = self.projects_closing;
            let anim_id = if closing {
                SharedString::from(format!(
                    "projects-popover-close-{}",
                    self.projects_close_gen
                ))
            } else {
                SharedString::from(format!("projects-popover-open-{}", self.projects_open_gen))
            };
            let current_root = self.project.as_ref().map(|p| p.root.clone());
            let shadow_color = match theme.mode {
                ThemeMode::Light => hsla(0.6, 0.12, 0.08, 0.12),
                ThemeMode::Dark => hsla(0.0, 0.0, 0.0, 0.45),
            };
            let recent_rows: Vec<AnyElement> = recent_projects
                .iter()
                .take(6)
                .enumerate()
                .map(|(idx, item)| {
                    let is_current = current_root.as_ref() == Some(&item.path);
                    let path_for_click = item.path.clone();
                    let short_path = abbreviate_path(&item.path);
                    let mut row = div()
                        .id(SharedString::from(format!("projects-popover-item-{idx}")))
                        .w_full()
                        .rounded(px(10.0))
                        .px(px(11.0))
                        .py(px(9.0))
                        .border_1()
                        .flex()
                        .flex_col()
                        .gap(px(2.0));
                    if is_current {
                        row = row
                            .bg(rgb(theme.surface_elevated))
                            .border_color(rgba(theme.border_strong))
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.close_projects(cx);
                            }));
                    } else {
                        row = row
                            .bg(rgb(theme.surface_primary))
                            .border_color(rgba(theme.border_subtle))
                            .cursor_pointer()
                            .hover(|s| {
                                s.bg(rgb(theme.surface_elevated))
                                    .border_color(rgba(theme.border_strong))
                            })
                            .active(|s| s.opacity(0.8))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.projects_open = false;
                                this.projects_closing = false;
                                this.start_scan(path_for_click.clone(), cx);
                            }));
                    }
                    row.child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .min_w_0()
                                    .flex_1()
                                    .truncate()
                                    .font_family(FONT_UI_FAMILY)
                                    .text_size(px(13.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(theme.text_primary))
                                    .child(item.name.clone()),
                            )
                            .children(is_current.then(|| {
                                div()
                                    .flex_shrink_0()
                                    .font_family(FONT_UI_FAMILY)
                                    .text_size(px(11.5))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(theme.accent_outgoing))
                                    .child("Open")
                            })),
                    )
                    .child(
                        div()
                            .truncate()
                            .font_family(FONT_MONO_FAMILY)
                            .text_size(px(11.0))
                            .text_color(rgb(theme.text_muted))
                            .child(short_path),
                    )
                    .into_any_element()
                })
                .collect();

            root = root.child(
                div()
                    .id("projects-popover-backdrop")
                    .absolute()
                    .inset_0()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| {
                            this.close_projects(cx);
                        }),
                    )
                    .child(
                        div()
                            .id("projects-popover-card")
                            .absolute()
                            .top(px(52.0))
                            .right(px(96.0))
                            .w(px(330.0))
                            .rounded(px(16.0))
                            .bg(rgb(theme.popover_bg))
                            .border_1()
                            .border_color(rgba(theme.border_strong))
                            .shadow(vec![BoxShadow {
                                color: shadow_color,
                                offset: point(px(0.0), px(14.0)),
                                blur_radius: px(32.0),
                                spread_radius: px(0.0),
                            }])
                            .p(px(14.0))
                            .flex()
                            .flex_col()
                            .gap(px(10.0))
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .child(
                                        div()
                                            .font_family(FONT_UI_FAMILY)
                                            .text_size(px(14.0))
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(rgb(theme.text_primary))
                                            .child("Projects"),
                                    )
                                    .child(
                                        div()
                                            .id("projects-welcome-btn")
                                            .px(px(9.0))
                                            .py(px(4.0))
                                            .rounded(px(7.0))
                                            .cursor_pointer()
                                            .font_family(FONT_UI_FAMILY)
                                            .text_size(px(12.5))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(rgb(theme.text_secondary))
                                            .hover(|s| {
                                                s.bg(rgba(theme.control_hover_bg))
                                                    .text_color(rgb(theme.text_primary))
                                            })
                                            .active(|s| s.opacity(0.78))
                                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                                this.projects_open = false;
                                                this.projects_closing = false;
                                                this.return_to_welcome(cx);
                                            }))
                                            .child("Welcome"),
                                    ),
                            )
                            .child(
                                div()
                                    .id("projects-open-folder-btn")
                                    .w_full()
                                    .h(px(36.0))
                                    .rounded(px(10.0))
                                    .bg(rgb(theme.primary_cta_bg))
                                    .border_1()
                                    .border_color(rgba(theme.border_strong))
                                    .cursor_pointer()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .font_family(FONT_UI_FAMILY)
                                    .text_size(px(13.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(theme.primary_cta_text))
                                    .active(|s| s.opacity(0.84))
                                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                        this.projects_open = false;
                                        this.projects_closing = false;
                                        this.prompt_open_folder(cx);
                                    }))
                                    .child("Open project folder"),
                            )
                            .child(div().flex().flex_col().gap(px(6.0)).children(recent_rows))
                            .with_animation(
                                anim_id,
                                ease_out_anim(if closing { 140 } else { POPOVER_TRANSITION_MS }),
                                move |el, t| {
                                    let p = if closing { 1.0 - t } else { t };
                                    el.opacity(p).top(px(44.0 + 8.0 * p))
                                },
                            ),
                    ),
            );
        }

        // Rex-style Themes popover overlay with smooth open + close transitions.
        if self.themes_open {
            let closing = self.themes_closing;
            let anim_id = if closing {
                SharedString::from(format!("themes-popover-close-{}", self.themes_close_gen))
            } else {
                SharedString::from(format!("themes-popover-open-{}", self.themes_open_gen))
            };
            root = root.child(
                div()
                    .id("themes-popover-backdrop")
                    .absolute()
                    .inset_0()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| {
                            this.close_themes(cx);
                        }),
                    )
                    .child(
                        div()
                            .absolute()
                            .top(px(52.0))
                            .right(px(16.0))
                            .child(self.themes_popover.clone())
                            .with_animation(
                                anim_id,
                                ease_out_anim(if closing { 140 } else { POPOVER_TRANSITION_MS }),
                                move |el, t| {
                                    let p = if closing { 1.0 - t } else { t };
                                    el.opacity(p).top(px(44.0 + 8.0 * p))
                                },
                            ),
                    ),
            );
        }

        root
    }
}

/// The Stack of the Map tab, with the selected file and its connections
/// marked, and the mouse wired to turn, move, zoom and select.
fn stack_map_element(
    stack: &mut StackState,
    proj: &ProjectState,
    theme: &ThemeTokens,
    weak: gpui::WeakEntity<ShellWindow>,
    window: &mut Window,
) -> AnyElement {
    let reduce_motion = platform::reduce_motion_enabled();
    let scene = stack.scene_for(&proj.root, &proj.index);
    if stack.keeps_moving(reduce_motion) {
        let handle = weak.clone();
        window.on_next_frame(move |_, cx| {
            let _ = handle.update(cx, |_, cx| cx.notify());
        });
    }

    // A selected function or class marks the block of its file, and a
    // file inside a folder block marks that folder.
    let selected_file = proj.selected_file_id.as_deref().and_then(|id| {
        let file = proj.index.file_of(proj.index.node_index(id)?)?;
        proj.index.nodes()[file].path.clone()
    });
    let selected = selected_file
        .as_deref()
        .and_then(|path| scene.block_id_of(path));
    let mut marks = StackMarks {
        selected: selected.clone(),
        hovered: stack.hovered.clone(),
        ..StackMarks::default()
    };
    let detail = proj
        .selected_file_id
        .as_deref()
        .filter(|_| selected.is_some())
        .and_then(|id| proj.index.node_detail(id));
    if let Some(detail) = detail {
        // The same lists as the panel's "Used by" and "Uses", as blocks.
        let blocks = |neighbors: &[und_core::view::Neighbor]| {
            let mut ids: Vec<String> = neighbors
                .iter()
                .filter(|neighbor| !neighbor.test)
                .filter_map(|neighbor| scene.block_id_of(neighbor.path.as_deref()?))
                .filter(|id| Some(id) != selected.as_ref())
                .collect();
            ids.sort();
            ids.dedup();
            ids
        };
        marks.used_by = blocks(&detail.used_by);
        marks.uses = blocks(&detail.uses);
    }

    let on_back = weak.clone();
    let (on_press, on_move, on_release, on_scroll) =
        (weak.clone(), weak.clone(), weak.clone(), weak);
    render_stack_canvas(StackCanvasProps {
        scene,
        camera: stack.camera_now(reduce_motion),
        theme,
        marks,
        folder: stack.opened_folder().map(str::to_string),
        frame: stack.frame.clone(),
        log: stack.log.clone(),
        actions: StackActions {
            on_back: Rc::new(move |_window, cx| {
                let _ = on_back.update(cx, |this, cx| {
                    this.stack.close_folder();
                    cx.notify();
                });
            }),
            on_press: Rc::new(move |position, _window, cx| {
                let _ = on_press.update(cx, |this, _| this.stack.press(position));
            }),
            on_move: Rc::new(move |position, pressed, _window, cx| {
                let _ = on_move.update(cx, |this, cx| {
                    if this.stack.pointer_moved(position, pressed) {
                        cx.notify();
                    }
                });
            }),
            on_release: Rc::new(move |position, _window, cx| {
                let _ = on_release.update(cx, |this, cx| this.stack_released(position, cx));
            }),
            on_scroll: Rc::new(move |dx, dy, zooms, _window, cx| {
                let _ = on_scroll.update(cx, |this, cx| {
                    if zooms {
                        this.stack.zoom_by((dy * 0.0035).clamp(-0.18, 0.18), false);
                    } else {
                        this.stack.pan_by(dx, dy);
                    }
                    cx.notify();
                });
            }),
        },
    })
}

fn format_file_count(count: usize) -> String {
    if count == 1 {
        "1 file".to_string()
    } else {
        format!("{count} files")
    }
}

fn format_scan_progress(progress: ScanProgress) -> (String, f32) {
    match progress {
        ScanProgress::Reading { done, total } => {
            if total == 0 {
                ("Reading files".to_string(), 0.25)
            } else {
                let frac = 0.1 + 0.72 * (done as f32 / total as f32);
                (format!("Reading {done} of {total} files"), frac)
            }
        }
        ScanProgress::Linking => ("Linking files into a map".to_string(), 0.88),
        ScanProgress::Saving => ("Saving map".to_string(), 0.96),
    }
}

fn folder_display_name(path: &Path) -> String {
    path.file_name()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
        .unwrap_or_else(|| path.display().to_string())
}

fn abbreviate_path(path: &Path) -> String {
    if let Some(home) = dirs::home_dir() {
        if let Ok(rel) = path.strip_prefix(&home) {
            return format!("~/{}", rel.display());
        }
    }
    path.display().to_string()
}

/// Helper used by `main.rs` to open a new ShellWindow with consistent cross-platform options.
pub fn open_shell_window(
    initial_path: Option<PathBuf>,
    open_themes_on_start: bool,
    launch_overrides: LaunchOverrides,
    cx: &mut App,
) -> anyhow::Result<()> {
    let glass = platform::detect_glass_support();
    let window_size = if initial_path.is_some() {
        gpui::size(px(1420.0), px(860.0))
    } else {
        gpui::size(px(1060.0), px(720.0))
    };
    let options = platform::window_options(
        "und",
        window_size,
        gpui::size(px(760.0), px(540.0)),
        glass,
        cx,
    );

    cx.open_window(options, |window, cx| {
        cx.update_global::<ThemeStore, _>(|store, _| {
            store.sync_system_appearance(window.appearance());
        });
        cx.new(|cx| {
            ShellWindow::new(
                initial_path,
                open_themes_on_start,
                launch_overrides,
                window,
                cx,
            )
        })
    })?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_scan_progress_plainly_without_punctuation_clutter() {
        let (label, frac) = format_scan_progress(ScanProgress::Reading {
            done: 200,
            total: 400,
        });
        assert_eq!(label, "Reading 200 of 400 files");
        assert!(frac > 0.4 && frac < 0.6);

        let (linking, link_frac) = format_scan_progress(ScanProgress::Linking);
        assert_eq!(linking, "Linking files into a map");
        assert!(link_frac > frac);
    }
}
