//! Welcome screen and cross-platform application shell.
//!
//! Cold launches present a calm folder picker (`Open a project folder`), drag-and-drop
//! target, recent projects list with plain-English summaries, and a live background
//! progress bar backed by `und_core::scan_with_progress`. Once scanned (or when a
//! folder path is passed via CLI), the window transitions into the 4-tab shell
//! (`Map`, `Story`, `Quiz`, `Changes`) ready for full tab views.

use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use gpui::{
    div, px, relative, rgb, rgba, svg, AnyElement, App, AppContext, BorrowAppContext, ClickEvent,
    Context, Entity, ExternalPaths, FontWeight, InteractiveElement, IntoElement, MouseButton,
    ParentElement, PathPromptOptions, Render, SharedString, StatefulInteractiveElement, Styled,
    Subscription, Window, WindowControlArea,
};
use und_core::overview::Overview;
use und_core::store::Store;
use und_core::view::GraphIndex;
use und_core::{scan_with_progress, ScanOptions, ScanProgress};

use crate::assets::{icon_path_for_file, FONT_MONO_FAMILY, FONT_UI_FAMILY, UND_MARK};
use crate::canvas::overview::{OverviewCanvas, StoryState};
use crate::platform;
use crate::theme::{RecentProject, ThemeStore, ThemeTokens};
use crate::views::story_sheet::StorySheet;
use crate::views::themes_popover::ThemesPopover;

/// The four core navigation pillars of the redesigned desktop shell.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShellTab {
    Map,
    Story,
    Quiz,
    Changes,
}

impl ShellTab {
    pub const ALL: [Self; 4] = [Self::Map, Self::Story, Self::Quiz, Self::Changes];

    pub fn label(self) -> &'static str {
        match self {
            Self::Map => "Map",
            Self::Story => "Story",
            Self::Quiz => "Quiz",
            Self::Changes => "Changes",
        }
    }
}

/// Live progress state shown while scanning a folder on the background executor.
#[derive(Debug, Clone)]
struct ScanState {
    folder_name: String,
    stage_label: String,
    fraction: f32,
}

/// Scanned project loaded in memory for the active window.
pub struct LoadedProject {
    pub root: PathBuf,
    pub name: String,
    pub index: Arc<GraphIndex>,
    pub overview: Overview,
    pub node_count: usize,
    pub edge_count: usize,
    pub elapsed_ms: u128,
}

/// Root GPUI view hosting the cross-platform titlebar, Welcome flow, loaded
/// project shell, and live Rex-style Themes popover.
pub struct ShellWindow {
    themes_popover: Entity<ThemesPopover>,
    themes_open: bool,
    scanning: Option<ScanState>,
    error_message: Option<String>,
    notice_message: Option<String>,
    project: Option<LoadedProject>,
    story_state: Option<Entity<StoryState>>,
    story_canvas: Option<Entity<OverviewCanvas>>,
    story_sheet: Option<Entity<StorySheet>>,
    _story_sub: Option<Subscription>,
    active_tab: ShellTab,
    _appearance_sub: Subscription,
}

impl ShellWindow {
    pub fn new(
        initial_path: Option<PathBuf>,
        open_themes_on_start: bool,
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
        let mut this = Self {
            themes_popover,
            themes_open: open_themes_on_start,
            scanning: None,
            error_message: None,
            notice_message: None,
            project: None,
            story_state: None,
            story_canvas: None,
            story_sheet: None,
            _story_sub: None,
            active_tab: initial_tab_from_env(),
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
        self.themes_open = !self.themes_open;
        cx.notify();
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
        self.notice_message = None;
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
            Ok::<LoadedProject, anyhow::Error>(LoadedProject {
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
                    Ok(loaded) => {
                        let recent = RecentProject {
                            path: loaded.root.clone(),
                            name: loaded.name.clone(),
                            summary: loaded.overview.summary.clone(),
                            file_count: loaded.overview.files,
                            code_file_count: loaded.overview.code_files,
                        };
                        cx.update_global::<ThemeStore, _>(|store, _| {
                            store.record_recent_project(recent);
                        });
                        view.attach_story_views(&loaded, cx);
                        view.project = Some(loaded);
                        view.active_tab = initial_tab_from_env();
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

    fn attach_story_views(&mut self, loaded: &LoadedProject, cx: &mut Context<Self>) {
        let mut initial_state = StoryState::from_project(
            &loaded.name,
            &loaded.index,
            &loaded.overview,
            loaded.elapsed_ms,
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
            move |_part_id: String, part_name: String, _window: &mut Window, cx: &mut App| {
                let _ = shell_for_part.update(cx, |this, cx| {
                    this.active_tab = ShellTab::Map;
                    this.notice_message = Some(format!("Focused {part_name} on Map"));
                    cx.notify();
                });
            },
        );

        let shell_for_canvas_file = cx.entity().downgrade();
        let on_canvas_file = Rc::new(move |file_id: String, _window: &mut Window, cx: &mut App| {
            let _ = shell_for_canvas_file.update(cx, |this, cx| {
                this.open_project_file(&file_id, cx);
            });
        });

        let shell_for_sheet_file = cx.entity().downgrade();
        let on_sheet_file = Rc::new(move |file_id: String, _window: &mut Window, cx: &mut App| {
            let _ = shell_for_sheet_file.update(cx, |this, cx| {
                this.open_project_file(&file_id, cx);
            });
        });

        let shell_for_jump = cx.entity().downgrade();
        let on_jump_to_map = Rc::new(move |_window: &mut Window, cx: &mut App| {
            let _ = shell_for_jump.update(cx, |this, cx| {
                this.active_tab = ShellTab::Map;
                cx.notify();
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
        self.error_message = None;
        self.notice_message = None;
        cx.notify();
    }

    fn open_project_file(&mut self, relative_path: &str, cx: &mut Context<Self>) {
        let Some(project) = &self.project else {
            return;
        };
        let full_path = project.root.join(relative_path);
        let pref = cx.global::<ThemeStore>().settings.editor;
        match platform::open_in_editor(&full_path, Some(1), pref) {
            Ok(cmd) => {
                self.notice_message =
                    Some(format!("Opened {} in {}", relative_path, cmd.editor_label));
            }
            Err(err) => {
                self.notice_message = Some(format!("Could not open editor: {err}"));
            }
        }
        cx.notify();
    }

    fn render_titlebar(
        &self,
        theme: &ThemeTokens,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let _ = window;
        let leading_inset = platform::leading_titlebar_inset();

        let brand_block = match &self.project {
            Some(project) => div()
                .h_full()
                .flex()
                .items_center()
                .gap(px(10.0))
                .window_control_area(WindowControlArea::Drag)
                .child(
                    svg()
                        .path(UND_MARK)
                        .w(px(16.0))
                        .h(px(19.0))
                        .flex_shrink_0()
                        .text_color(rgb(theme.text_primary)),
                )
                .child(
                    div()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .max_w(px(260.0))
                                .truncate()
                                .font_family(FONT_UI_FAMILY)
                                .text_size(px(13.5))
                                .font_weight(FontWeight::BOLD)
                                .text_color(rgb(theme.text_primary))
                                .child(project.name.clone()),
                        )
                        .child(
                            div()
                                .max_w(px(260.0))
                                .truncate()
                                .font_family(FONT_MONO_FAMILY)
                                .text_size(px(11.0))
                                .text_color(rgb(theme.text_muted))
                                .child(if self.active_tab == ShellTab::Story {
                                    self.story_state
                                        .as_ref()
                                        .map(|story| {
                                            let s = story.read(cx);
                                            format!(
                                                "Story: Step {} of {}",
                                                s.step_number(),
                                                s.total_steps()
                                            )
                                        })
                                        .unwrap_or_else(|| abbreviate_path(&project.root))
                                } else {
                                    abbreviate_path(&project.root)
                                }),
                        ),
                ),
            None => div()
                .h_full()
                .flex()
                .items_center()
                .window_control_area(WindowControlArea::Drag)
                .child(
                    svg()
                        .path(UND_MARK)
                        .w(px(16.0))
                        .h(px(19.0))
                        .text_color(rgb(theme.text_primary)),
                ),
        };

        let tabs_capsule = self.project.as_ref().map(|_| {
            let tab_items = ShellTab::ALL
                .into_iter()
                .map(|tab| {
                    let selected = tab == self.active_tab;
                    let id = SharedString::from(format!("tab-{}", tab.label()));
                    let mut btn = div()
                        .id(id)
                        .h(px(26.0))
                        .px(px(14.0))
                        .rounded_full()
                        .cursor_pointer()
                        .flex()
                        .items_center()
                        .justify_center()
                        .font_family(FONT_UI_FAMILY)
                        .text_size(px(12.5))
                        .font_weight(if selected {
                            FontWeight::SEMIBOLD
                        } else {
                            FontWeight::MEDIUM
                        })
                        .text_color(if selected {
                            rgb(theme.text_primary)
                        } else {
                            rgb(theme.text_secondary)
                        })
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.active_tab = tab;
                            cx.notify();
                        }))
                        .child(tab.label());
                    if selected {
                        btn = btn
                            .bg(rgba(theme.control_active_bg))
                            .border_1()
                            .border_color(rgba(theme.border_strong));
                    }
                    btn
                })
                .collect::<Vec<_>>();

            div()
                .h(px(34.0))
                .px(px(4.0))
                .rounded_full()
                .bg(rgba(theme.control_bg))
                .border_1()
                .border_color(rgba(theme.border_subtle))
                .flex()
                .items_center()
                .gap(px(2.0))
                .children(tab_items)
        });

        let mut themes_btn = div()
            .id("titlebar-themes-btn")
            .h(px(32.0))
            .px(px(14.0))
            .rounded_full()
            .cursor_pointer()
            .flex()
            .items_center()
            .justify_center()
            .font_family(FONT_UI_FAMILY)
            .text_size(px(12.5))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(rgb(theme.text_primary))
            .border_1()
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.toggle_themes(cx);
            }))
            .child("Themes");

        if self.themes_open {
            themes_btn = themes_btn
                .bg(rgba(theme.control_hover_bg))
                .border_color(rgba(theme.border_strong));
        } else {
            themes_btn = themes_btn
                .bg(rgba(theme.control_bg))
                .border_color(rgba(theme.border_subtle));
        }

        let custom_controls = if platform::uses_custom_window_controls() {
            Some(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .ml(px(8.0))
                    .child(
                        div()
                            .id("win-ctrl-min")
                            .w(px(28.0))
                            .h(px(28.0))
                            .rounded(px(8.0))
                            .cursor_pointer()
                            .window_control_area(WindowControlArea::Min)
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_size(px(13.0))
                            .text_color(rgb(theme.text_secondary))
                            .hover(|s| s.bg(rgba(theme.control_hover_bg)))
                            .on_click(|_, window, _| window.minimize_window())
                            .child("-"),
                    )
                    .child(
                        div()
                            .id("win-ctrl-max")
                            .w(px(28.0))
                            .h(px(28.0))
                            .rounded(px(8.0))
                            .cursor_pointer()
                            .window_control_area(WindowControlArea::Max)
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_size(px(13.0))
                            .text_color(rgb(theme.text_secondary))
                            .hover(|s| s.bg(rgba(theme.control_hover_bg)))
                            .on_click(|_, window, _| window.zoom_window())
                            .child("+"),
                    )
                    .child(
                        div()
                            .id("win-ctrl-close")
                            .w(px(28.0))
                            .h(px(28.0))
                            .rounded(px(8.0))
                            .cursor_pointer()
                            .window_control_area(WindowControlArea::Close)
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_size(px(13.0))
                            .text_color(rgb(theme.text_secondary))
                            .hover(|s| s.bg(rgb(theme.accent_danger)).text_color(rgb(0xFFFFFF)))
                            .on_click(|_, window, _| window.remove_window())
                            .child("x"),
                    ),
            )
        } else {
            None
        };

        let bar = div()
            .h(px(54.0))
            .w_full()
            .bg(rgb(theme.window_bg_opaque))
            .pl(leading_inset)
            .pr(px(16.0))
            .flex()
            .items_center()
            .justify_between()
            .child(brand_block)
            .child(
                div()
                    .flex_1()
                    .h_full()
                    .window_control_area(WindowControlArea::Drag),
            )
            .children(tabs_capsule)
            .child(
                div()
                    .flex_1()
                    .h_full()
                    .window_control_area(WindowControlArea::Drag),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .children(self.project.as_ref().map(|_| {
                        div()
                            .id("titlebar-open-another-btn")
                            .h(px(32.0))
                            .px(px(12.0))
                            .rounded_full()
                            .bg(rgba(theme.control_bg))
                            .border_1()
                            .border_color(rgba(theme.border_subtle))
                            .cursor_pointer()
                            .flex()
                            .items_center()
                            .justify_center()
                            .font_family(FONT_UI_FAMILY)
                            .text_size(px(12.5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(theme.text_secondary))
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.return_to_welcome(cx);
                            }))
                            .child("Projects")
                    }))
                    .child(themes_btn)
                    .children(custom_controls),
            );
        bar.into_any_element()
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

        let recent_section = if recent_projects.is_empty() {
            None
        } else {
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

            Some(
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
                    ),
            )
        };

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

    fn render_project_shell(
        &self,
        project: &LoadedProject,
        theme: &ThemeTokens,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if self.active_tab == ShellTab::Story {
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
        }

        let part_cards = project
            .overview
            .parts
            .iter()
            .take(6)
            .map(|part| {
                let sample_file = project
                    .overview
                    .starts
                    .iter()
                    .find(|s| s.part == part.name)
                    .map(|s| s.id.clone());
                let icon_path = sample_file.as_deref().and_then(icon_path_for_file);

                div()
                    .w(px(316.0))
                    .rounded(px(14.0))
                    .bg(rgb(theme.surface_primary))
                    .border_1()
                    .border_color(rgba(theme.border_subtle))
                    .p(px(16.0))
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .min_w_0()
                                    .flex_1()
                                    .flex()
                                    .items_center()
                                    .gap(px(8.0))
                                    .children(icon_path.map(|icon| {
                                        svg()
                                            .path(icon)
                                            .w(px(15.0))
                                            .h(px(15.0))
                                            .flex_shrink_0()
                                            .text_color(rgb(theme.accent_outgoing))
                                    }))
                                    .child(
                                        div()
                                            .max_w(px(212.0))
                                            .line_clamp(1)
                                            .text_ellipsis()
                                            .font_family(FONT_UI_FAMILY)
                                            .text_size(px(14.0))
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(rgb(theme.text_primary))
                                            .child(part.name.clone()),
                                    ),
                            )
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .font_family(FONT_UI_FAMILY)
                                    .text_size(px(11.5))
                                    .text_color(rgb(theme.text_muted))
                                    .child(format_file_count(part.files)),
                            ),
                    )
                    .child(
                        div()
                            .font_family(FONT_MONO_FAMILY)
                            .text_size(px(11.5))
                            .text_color(rgb(theme.text_muted))
                            .child(if part.folder.is_empty() {
                                "project root".to_string()
                            } else {
                                part.folder.clone()
                            }),
                    )
                    .child(
                        div()
                            .font_family(FONT_UI_FAMILY)
                            .text_size(px(12.5))
                            .text_color(rgb(theme.text_secondary))
                            .child(part.line.clone()),
                    )
            })
            .collect::<Vec<_>>();

        let start_rows = project
            .overview
            .starts
            .iter()
            .take(5)
            .enumerate()
            .map(|(idx, start)| {
                let rel_path = start.id.clone();
                let icon_path = icon_path_for_file(&start.id);
                let btn_id = SharedString::from(format!("open-start-file-{idx}"));
                div()
                    .w_full()
                    .rounded(px(11.0))
                    .bg(rgb(theme.surface_elevated))
                    .border_1()
                    .border_color(rgba(theme.border_subtle))
                    .px(px(14.0))
                    .py(px(10.0))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(12.0))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(10.0))
                            .children(icon_path.map(|icon| {
                                svg()
                                    .path(icon)
                                    .w(px(15.0))
                                    .h(px(15.0))
                                    .text_color(rgb(theme.accent_outgoing))
                            }))
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(2.0))
                                    .child(
                                        div()
                                            .font_family(FONT_UI_FAMILY)
                                            .text_size(px(13.0))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(rgb(theme.text_primary))
                                            .child(start.part.clone()),
                                    )
                                    .child(
                                        div()
                                            .font_family(FONT_MONO_FAMILY)
                                            .text_size(px(11.5))
                                            .text_color(rgb(theme.text_muted))
                                            .child(start.id.clone()),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .id(btn_id)
                            .flex_shrink_0()
                            .px(px(12.0))
                            .py(px(6.0))
                            .rounded(px(9.0))
                            .bg(rgb(theme.surface_primary))
                            .border_1()
                            .border_color(rgba(theme.border_strong))
                            .cursor_pointer()
                            .font_family(FONT_UI_FAMILY)
                            .text_size(px(12.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(theme.text_primary))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.open_project_file(&rel_path, cx);
                            }))
                            .child("Open in editor"),
                    )
            })
            .collect::<Vec<_>>();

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
            .child(
                // Main canvas workspace area.
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .p(px(28.0))
                    .flex()
                    .flex_col()
                    .gap(px(20.0))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(6.0))
                            .child(
                                div()
                                    .font_family(FONT_UI_FAMILY)
                                    .text_size(px(20.0))
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(rgb(theme.text_primary))
                                    .child(format!(
                                        "{} ({})",
                                        project.name,
                                        self.active_tab.label()
                                    )),
                            )
                            .child(
                                div()
                                    .font_family(FONT_UI_FAMILY)
                                    .text_size(px(13.5))
                                    .text_color(rgb(theme.text_secondary))
                                    .child(project.overview.summary.clone()),
                            )
                            .child(
                                div()
                                    .font_family(FONT_UI_FAMILY)
                                    .text_size(px(12.0))
                                    .text_color(rgb(theme.text_muted))
                                    .child(format!(
                                        "{} code files of {} total scanned in {} ms",
                                        project.overview.code_files,
                                        project.overview.files,
                                        project.elapsed_ms
                                    )),
                            ),
                    )
                    .child(div().flex().flex_wrap().gap(px(14.0)).children(part_cards)),
            )
            .child(
                // Right docked inspection sheet matching wCzIU.png / EFPzU.png width (420px).
                div()
                    .w(px(420.0))
                    .flex_shrink_0()
                    .h_full()
                    .bg(rgb(theme.surface_sheet))
                    .border_l_1()
                    .border_color(rgba(theme.border_subtle))
                    .p(px(24.0))
                    .flex()
                    .flex_col()
                    .gap(px(16.0))
                    .child(
                        div()
                            .font_family(FONT_UI_FAMILY)
                            .text_size(px(16.0))
                            .font_weight(FontWeight::BOLD)
                            .text_color(rgb(theme.text_primary))
                            .child("Where this project starts"),
                    )
                    .child({
                        let mut langs: Vec<(String, usize)> =
                            project.index.languages().into_iter().collect();
                        langs.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
                        let lang_summary = if langs.is_empty() {
                            "no parsed code languages".to_string()
                        } else {
                            langs
                                .into_iter()
                                .take(4)
                                .map(|(lang, _)| lang)
                                .collect::<Vec<_>>()
                                .join(", ")
                        };
                        div()
                            .font_family(FONT_UI_FAMILY)
                            .text_size(px(13.0))
                            .text_color(rgb(theme.text_secondary))
                            .child(format!(
                                "Graph ready in memory ({} nodes, {} edges, languages: {}).",
                                project.node_count, project.edge_count, lang_summary
                            ))
                    })
                    .child(div().flex().flex_col().gap(px(8.0)).children(start_rows))
                    .children(self.notice_message.as_ref().map(|msg| {
                        div()
                            .font_family(FONT_UI_FAMILY)
                            .text_size(px(12.0))
                            .text_color(rgb(theme.text_muted))
                            .child(msg.clone())
                    })),
            )
            .into_any_element()
    }
}

impl Render for ShellWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let store = cx.global::<ThemeStore>();
        let theme = store.active.clone();
        let use_glass = store.use_glass;
        let recent_projects = store.settings.recent_projects.clone();

        let body = match &self.project {
            Some(project) => self.render_project_shell(project, &theme, cx),
            None => self.render_welcome(&theme, &recent_projects, cx),
        };

        let mut root = div()
            .id("und-shell-root")
            .relative()
            .size_full()
            .bg(theme.window_surface(use_glass))
            .text_color(rgb(theme.text_primary))
            .font_family(FONT_UI_FAMILY)
            .flex()
            .flex_col()
            .on_drop(cx.listener(|this, paths: &ExternalPaths, _, cx| {
                if let Some(first) = paths.paths().first() {
                    this.start_scan(first.clone(), cx);
                }
            }))
            .child(self.render_titlebar(&theme, window, cx))
            .child(body);

        if self.themes_open {
            root = root.child(
                div()
                    .id("themes-popover-backdrop")
                    .absolute()
                    .inset_0()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| {
                            this.themes_open = false;
                            cx.notify();
                        }),
                    )
                    .child(
                        div()
                            .absolute()
                            .top(px(52.0))
                            .right(px(16.0))
                            .child(self.themes_popover.clone()),
                    ),
            );
        }

        root
    }
}

fn initial_tab_from_env() -> ShellTab {
    match std::env::var("UND_INITIAL_TAB")
        .ok()
        .as_deref()
        .map(str::trim)
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        Some("story") => ShellTab::Story,
        Some("quiz") => ShellTab::Quiz,
        Some("changes") => ShellTab::Changes,
        _ => ShellTab::Map,
    }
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
    cx: &mut App,
) -> anyhow::Result<()> {
    let glass = platform::detect_glass_support();
    let window_size = if initial_path.is_some() {
        gpui::size(px(1360.0), px(840.0))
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
        cx.new(|cx| ShellWindow::new(initial_path, open_themes_on_start, window, cx))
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
