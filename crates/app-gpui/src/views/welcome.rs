//! Welcome screen and cross-platform application shell hosting the 52px
//! titlebar, 4-Shelf Territory Map, docked 440px inline Code Proof sheet,
//! live Find search modal, and Rex-style Themes popover.

use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use gpui::{
    div, hsla, point, px, relative, rgb, rgba, svg, AnimationExt, AnyElement, App, AppContext,
    BorrowAppContext, BoxShadow, ClickEvent, ClipboardItem, Context, Entity, ExternalPaths,
    FocusHandle, FontWeight, InteractiveElement, IntoElement, KeyDownEvent, MouseButton,
    ParentElement, PathPromptOptions, Pixels, Point, Render, ScrollDelta, ScrollWheelEvent,
    SharedString, StatefulInteractiveElement, Styled, Subscription, Window,
};
use und_core::catchup::{CatchUp, Knows, Understood};
use und_core::layout_territory::TerritoryCard;
use und_core::overview::Overview;
use und_core::pins::{in_pinned_folder, Pins};
use und_core::store::Store;
use und_core::view::GraphIndex;
use und_core::{scan, ScanOptions, ScanProgress, ScanStopped};

use crate::agent::{self, AgentDid, AgentMark, AgentTrail};
use crate::anim::{
    ease_out_anim, lerp, CameraTween, CAMERA_GLIDE_MS, PAGE_TRANSITION_MS, POPOVER_CLOSE_MS,
    POPOVER_TRANSITION_MS, SHEET_TRANSITION_MS,
};
use crate::assets::{FONT_MONO_FAMILY, FONT_UI_FAMILY, UND_WORDMARK};
use crate::canvas::overview::{StoryState, StoryStop};
use crate::canvas::parts::{
    focus_target_for_file, CatchUpFocus, ChangeAccent, ChangeMark, ChangesFocus, ChoiceVisual,
    FocusTarget, PartsPicture, PartsState, QuizChoiceMark, QuizFocus, StoryFocus, TabFocus,
};
use crate::canvas::parts_explain::{agent_overhead, out_of_date_from_store};
use crate::canvas::parts_features::OutOfDate;
use crate::canvas::stack::{
    render_stack_canvas, render_view_switch, FlagSign, StackActions, StackCamera, StackCanvasProps,
    StackClick, StackFlag, StackMarks, StackSettings, StackState,
};
use crate::canvas::territory::{
    render_territory_canvas, TerritoryCallbacks, TerritoryCanvasProps, RESPONSIVE_STACK_WIDTH,
};
use crate::catchup::{self, CatchUpRun};
use crate::platform;
use crate::sound::{self, Moment};
use crate::state::{
    ActiveTab, CameraState, LabelMode, LaunchOverrides, ProjectState, QuizSessionSlot,
    RepoPreferencesStore,
};
use crate::theme::{ExplainProgress, RecentProject, ThemeMode, ThemeStore, ThemeTokens};
use crate::views::agent_logo::{
    resolve_agent_snapshot, AgentBadgeState, AgentSnapshot, AgentStatusInputs,
    SHINE_CONNECTED_CADENCE_MS, SHINE_HOVER_COOLDOWN_MS,
};
use crate::views::ask_bar::{
    render_ask_bar, render_ask_trigger, AskBarActions, AskBarProps, AskBarState,
};
use crate::views::catchup_sheet::{render_catch_up_sheet, CatchUpSheetActions, CatchUpSheetProps};
use crate::views::changes::{
    load_recent_commits, render_changes_panel, ChangeKind, ChangesActions, ChangesCanvasProps,
    ChangesListCache,
};
use crate::views::code_sheet::{
    render_code_sheet, CachedCodeProof, CodeSheetActions, CodeSheetProps, NeighborListTab,
};
use crate::views::diff_sheet::{
    diff_fingerprint, render_diff_sheet, CachedDiffProof, DiffSheetActions, DiffSheetProps,
};
use crate::views::frame::workspace;
use crate::views::glass::{
    animated_glass_switch, glass_card, glass_panel, glass_pill, glass_surface_layer,
    AnimatedSwitchOption, GlassPillStyle, GlassSurfaceTone, SwitchGlideState, PILL_HEIGHT_ACTION,
    PILL_HEIGHT_SWITCH, POPOVER_RADIUS,
};
use crate::views::glass_button::glass_button;
use crate::views::outline_sheet::{
    render_outline_sheet, OutlineCache, OutlineOffer, OutlineSheetProps,
};
use crate::views::quiz_sheet::{render_quiz_sheet, QuizSheetActions, QuizSheetProps};
use crate::views::search_modal::{render_search_modal, SearchModalActions, SearchModalProps};
use crate::views::story_sheet::{StoryExtraActions, StorySheet};
use crate::views::themes_popover::{PanelKey, SettingsSection, ThemesPopover};
use crate::views::toolbar::{render_toolbar, ToolbarActions, ToolbarProps};
use crate::watch::SaveWatch;
use crate::{
    ChooseAgent, CloseOverlay, OpenFolder, OpenSearch, OpenSettings, TabChanges, TabMap, TabQuiz,
    TabStory, ZoomFit, ZoomIn, ZoomOut,
};
use futures::StreamExt;
use gpui::prelude::FluentBuilder;
use und_core::layout_stack::{build_stack, stress_scene, StackScene, StackStep};

/// Inline Liquid Glass popover shown when a user clicks a 3D block or
/// feature directly inside full-canvas Story mode.
#[derive(Debug, Clone)]
struct StoryBlockPopover {
    title: String,
    about: String,
    file_path: Option<String>,
    line: u32,
    feature_key: Option<String>,
}

/// Live progress state shown while scanning a folder on the background executor.
#[derive(Debug, Clone)]
struct ScanState {
    /// Tells this reading from one started after it was stopped.
    id: u64,
    folder_name: String,
    stage_label: String,
    fraction: f32,
    /// Set by "Stop": the reading ends early and saves nothing.
    stop: Arc<AtomicBool>,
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
    /// Stands for the files as they were scanned (`Store::files_print`).
    files_print: String,
    /// Someone else (or another folder) made this map (`!Store::is_mine`).
    foreign: bool,
    /// The person's own map copied from another folder (`Store::made_for_folder`).
    from_folder: Option<String>,
    /// The map lives in und's private cache folder because `.und` is read-only.
    cached_map: bool,
    /// One-time notice shown on first open of a cached read-only map.
    cache_notice: Option<String>,
    /// The new picture of the project, when it has a web app and a server.
    parts: Option<PartsPicture>,
    /// What changed since an agent explained the project (board B6).
    out_of_date: Option<OutOfDate>,
}

/// The project read again while it is open.
enum MapReload {
    /// No file differs: the picture stays.
    Same,
    Changed {
        index: Arc<GraphIndex>,
        overview: Box<Overview>,
        node_count: usize,
        edge_count: usize,
        files_print: String,
        foreign: bool,
        from_folder: Option<String>,
        cached_map: bool,
        cache_notice: Option<String>,
        parts: Option<Box<PartsPicture>>,
        out_of_date: Option<OutOfDate>,
    },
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
    /// How many readings were started, to tell them apart.
    scan_count: u64,
    /// While set, a reading waits before it starts (for window tests that
    /// click during a reading).
    #[cfg(test)]
    hold_scans: Arc<AtomicBool>,
    error_message: Option<String>,
    /// The folder whose map could not be read as a map: the welcome
    /// screen offers to make a new one (`make_new_map`).
    pub(crate) broken_map: Option<PathBuf>,
    /// The folder of the open project was moved or deleted while it was
    /// open (`watch_agent` looks). The window says so and offers the way
    /// back to the projects.
    folder_gone: bool,
    /// "Start fresh" was clicked once on a building-only foreign map: the
    /// strip asks for confirmation ("Yes, start fresh" / "Keep map").
    foreign_fresh_asked: bool,
    project: Option<ProjectState>,
    story_state: Option<Entity<StoryState>>,
    story_sheet: Option<Entity<StorySheet>>,
    _story_sub: Option<Subscription>,
    cached_proof: Option<CachedCodeProof>,
    cached_diff_proof: Option<CachedDiffProof>,
    changes_list_cache: ChangesListCache,
    expanded_neighbors: Option<NeighborListTab>,
    show_full_file: bool,
    drag_last_pos: Option<Point<Pixels>>,
    drag_moved: bool,
    prev_tab: ActiveTab,
    tab_change_gen: u64,
    themes_open_gen: u64,
    search_open_gen: u64,
    search_caret_visible: bool,
    search_caret_gen: u64,
    search_caret_pending: bool,
    sheet_anim_gen: u64,
    visual_camera: CameraState,
    last_target_camera: CameraState,
    camera_tween: Option<CameraTween>,
    /// Bypasses the 220ms `CameraTween` for direct continuous trackpad pixel
    /// scrolls and pinches while keeping smooth easing for discrete mouse wheels
    /// (`ScrollDelta::Lines`) and Fit/+/- buttons.
    snap_territory_camera: bool,
    root_focus: FocusHandle,
    search_focus: FocusHandle,
    ask_focus: FocusHandle,
    /// Floating code-verified Ask bar state (Map & Story).
    ask_bar: AskBarState,
    ask_closing: bool,
    ask_open_gen: u64,
    ask_close_gen: u64,
    story_enter_gen: u64,
    /// Clicked 3D block/feature popover inside full-canvas Story mode.
    story_picked_block: Option<StoryBlockPopover>,
    /// Layered `How it works` toggle: starts `false` (conceptual stages first)
    /// and reveals verified code on demand via `"Show code"`.
    show_walk_code: bool,
    walk_card_enter_gen: u64,
    walk_stage_switch: SwitchGlideState,
    walk_stage_glide_prev: Option<usize>,
    walk_stage_glide_gen: u64,
    last_walk_stage: Option<(String, usize)>,
    walk_stage_gen: u64,
    walk_stage_slide_dir: f32,
    launch_overrides: LaunchOverrides,
    /// The Stack: the 3D picture of the Map tab.
    stack: StackState,
    /// `true` when the Map tab shows the flat shelves instead of the Stack.
    map_flat: bool,
    /// The new picture of a project with a web app and a server, which
    /// the Map shows instead of the Stack when the project fits it.
    parts: PartsState,
    /// `true` when the docked code sheet was explicitly opened over the
    /// parts picture (via Find, Story, Quiz, or Changes), so Esc closes it
    /// without disturbing a file selected on the building behind it.
    parts_code_sheet: bool,
    /// "what did you come for?": shown on the Map tab once each time a
    /// project is opened, until a way is chosen or Esc is pressed.
    ways_in: Option<ways_view::WaysIn>,
    /// The screen that chooses the agent, while it shows.
    agent_screen: Option<agent_view::AgentScreen>,
    /// The "make it yours" screen (board B5), while it shows.
    make_yours: Option<make_yours_view::MakeYoursScreen>,
    /// The arrow keys walk the outline list (after the O key), and do
    /// not step from block to block in the building.
    list_keys: bool,
    outline_cache: OutlineCache,
    /// The files and folders the person pinned as starting points for
    /// their agent (`.und/pins.json`).
    pins: Pins,
    /// What the person caught up with and which files they answered
    /// a question about (`.und/understood.json`).
    understood: Understood,
    /// The content hash of each file, as the last scan saw it.
    file_hashes: HashMap<String, String>,
    /// What an agent changed since the person last caught up.
    catch_up_offer: Option<CatchUp>,
    /// The person said "Not now" to the offer.
    catch_up_put_off: bool,
    /// The commit the project was at when the offer was read.
    catch_up_commit: Option<String>,
    /// The offer was read at least once for the open project.
    catch_up_read: bool,
    /// The catch-up the person is in. It takes the place of the Map.
    catch_up: Option<CatchUpRun>,
    /// What a coding agent does in the project right now.
    agent: AgentTrail,
    /// Verified live `und mcp` sessions observed via mtime-gated polling.
    live_mcp_sessions: Vec<und_core::agent_status::LiveMcpSession>,
    /// Top-bar agent logo pill hover and metallic-shine cadence state.
    agent_pill_hovered: bool,
    agent_pill_hover_gen: u64,
    agent_shine_gen: u64,
    agent_last_hover_glint: Option<Instant>,
    agent_last_badge_state: AgentBadgeState,
    agent_shine_timer_gen: u64,
    agent_shine_timer_active: bool,
    /// Tracks window deactivation so regaining focus after >=15s refreshes agents.
    last_window_inactive_at: Option<Instant>,
    /// Tracks whether `CliToolCenter` was running an action on the previous render
    /// so completion triggers an automatic agent re-check.
    cli_was_working: bool,
    /// Counts the projects opened, so that the watch of an earlier
    /// project stops.
    agent_watch_gen: u64,
    /// Wakes the watch of the open project at once. Used when the
    /// project closes, so that the watch and its file watcher stop.
    agent_wake: Option<(futures::channel::mpsc::Sender<()>, Arc<AtomicBool>)>,
    /// Counts the readings of the list of changes: only the newest one
    /// is shown.
    changes_gen: u64,
    /// Active offer, working, or failed agent run explaining the current change
    /// on the Changes tab.
    pub(super) change_run: Option<crate::canvas::parts_explain::ExplainRun>,
    /// Diff hash of the change that `change_run` was opened for, so edits or
    /// commit switches clear stale offers/runs automatically.
    change_run_hash: Option<String>,
    /// When the last save was heard of. `UND_WATCH_LOG=1` prints how
    /// long the map and the list took to follow it.
    last_save_ms: Option<i64>,
    /// Injected wall clock (Unix ms) for testing `should_auto_update` with
    /// zero `sleep()`.
    #[cfg(test)]
    test_now_ms: Option<i64>,
    /// Injected file path returned by `prompt_add_screenshot` in headless tests
    /// so tests never open native OS file dialogs.
    #[cfg(test)]
    pub(crate) next_screenshot_path: Option<PathBuf>,
    /// Number of times the file chooser path (`open_screenshot_file_chooser`)
    /// was invoked in headless tests (#286).
    #[cfg(test)]
    pub(crate) screenshot_file_chooser_opened: usize,
    /// The map's file as it was when the map was last read, and what
    /// stands for the files in it. See `reload_map`.
    map_stamp: Option<u128>,
    map_print: String,
    map_reloading: bool,
    /// `UND_KEYS=down,down,enter`: keys pressed once after the project
    /// opened, to test the keyboard without a hand on it.
    test_keys: Option<String>,
    /// The building that turns on the Welcome screen.
    welcome_stack: WelcomeStack,
    /// The recent project picked with the arrow keys on the Welcome screen.
    welcome_selected: Option<usize>,
    /// A redraw of the turning Welcome building is already on its way.
    welcome_tick_pending: bool,
    /// Listens for pinches on the trackpad for as long as the window
    /// lives (`platform::watch_pinch`).
    _pinch_watch: Option<platform::PinchWatch>,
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

        // A pinch on the trackpad zooms the picture. macOS hands it to
        // `watch_pinch` in the middle of its own work, so it only puts
        // the number into a channel, and the view takes it from there.
        let (pinch_in, mut pinches) = futures::channel::mpsc::unbounded::<f32>();
        let pinch_watch = platform::watch_pinch(move |by| {
            let _ = pinch_in.unbounded_send(by);
        });
        cx.spawn_in(window, async move |this, cx| {
            use futures::StreamExt;
            while let Some(mut by) = pinches.next().await {
                // The numbers that came since the last redraw are one step.
                while let Ok(more) = pinches.try_recv() {
                    by += more;
                }
                let alive = this.update_in(cx, |view, window, cx| view.pinched(by, window, cx));
                if alive.is_err() {
                    break;
                }
            }
        })
        .detach();

        let themes_popover = cx.new(|_| ThemesPopover::new());
        agent_view::look_for_agents(cx);
        let root_focus = cx.focus_handle();
        let search_focus = cx.focus_handle();
        let ask_focus = cx.focus_handle();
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
            scan_count: 0,
            #[cfg(test)]
            hold_scans: Arc::new(AtomicBool::new(false)),
            error_message: None,
            broken_map: None,
            folder_gone: false,
            foreign_fresh_asked: false,
            project: None,
            story_state: None,
            story_sheet: None,
            _story_sub: None,
            cached_proof: None,
            cached_diff_proof: None,
            changes_list_cache: ChangesListCache::new(),
            expanded_neighbors: None,
            show_full_file: false,
            drag_last_pos: None,
            drag_moved: false,
            prev_tab: ActiveTab::Map,
            tab_change_gen: 0,
            themes_open_gen: 0,
            search_open_gen: 0,
            search_caret_visible: true,
            search_caret_gen: 0,
            search_caret_pending: false,
            sheet_anim_gen: 0,
            visual_camera: CameraState::default(),
            last_target_camera: CameraState::default(),
            camera_tween: None,
            snap_territory_camera: false,
            root_focus,
            search_focus,
            ask_focus,
            ask_bar: AskBarState::default(),
            ask_closing: false,
            ask_open_gen: 0,
            ask_close_gen: 0,
            story_enter_gen: 0,
            story_picked_block: None,
            show_walk_code: false,
            walk_card_enter_gen: 0,
            walk_stage_switch: SwitchGlideState::default(),
            walk_stage_glide_prev: None,
            walk_stage_glide_gen: 0,
            last_walk_stage: None,
            walk_stage_gen: 0,
            walk_stage_slide_dir: 1.0,
            launch_overrides,
            stack: StackState::new(StackSettings::from_env()),
            map_flat: false,
            parts: PartsState::new(),
            parts_code_sheet: false,
            ways_in: None,
            agent_screen: None,
            make_yours: None,
            list_keys: false,
            outline_cache: OutlineCache::new(),
            pins: Pins::default(),
            understood: Understood::default(),
            file_hashes: HashMap::new(),
            catch_up_offer: None,
            catch_up_put_off: false,
            catch_up_commit: None,
            catch_up_read: false,
            catch_up: None,
            agent: AgentTrail::default(),
            live_mcp_sessions: Vec::new(),
            agent_pill_hovered: false,
            agent_pill_hover_gen: 0,
            agent_shine_gen: 0,
            agent_last_hover_glint: None,
            agent_last_badge_state: AgentBadgeState::Disconnected,
            agent_shine_timer_gen: 0,
            agent_shine_timer_active: false,
            last_window_inactive_at: None,
            cli_was_working: false,
            agent_watch_gen: 0,
            agent_wake: None,
            changes_gen: 0,
            change_run: None,
            change_run_hash: None,
            last_save_ms: None,
            #[cfg(test)]
            test_now_ms: None,
            #[cfg(test)]
            next_screenshot_path: None,
            #[cfg(test)]
            screenshot_file_chooser_opened: 0,
            map_stamp: None,
            map_print: String::new(),
            map_reloading: false,
            test_keys: std::env::var("UND_KEYS").ok(),
            welcome_stack: WelcomeStack::new(),
            welcome_selected: None,
            welcome_tick_pending: false,
            _pinch_watch: pinch_watch,
            _appearance_sub: appearance_sub,
        };
        this.load_welcome_stack(cx);
        // The picture's idle motion stops while the window is not the
        // active one, and starts again when it is. Regaining focus after >=15s
        // away also re-checks installed agents cleanly in the background.
        this.parts
            .keep(cx.observe_window_activation(window, |this, window, cx| {
                this.on_window_activation_changed(window.is_window_active(), cx);
                cx.notify();
            }));

        if let Some(path) = initial_path {
            this.start_scan(path, cx);
        }
        this
    }

    /// "Stop" while a project is read: the reading ends, and the welcome
    /// screen is as it was before. Returns `true` when a reading was
    /// stopped.
    pub fn stop_scan(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(scan) = self.scanning.take() else {
            return false;
        };
        scan.stop.store(true, Ordering::Relaxed);
        sound::play(Moment::Press);
        cx.notify();
        true
    }

    /// Updates the open project's cached `ExplainProgress` in `ThemeStore`
    /// strictly from the picture already loaded in memory (zero disk/SQLite I/O).
    pub(super) fn sync_recent_explain_progress(&self, cx: &mut Context<Self>) {
        let Some(proj) = self.project.as_ref() else {
            return;
        };
        let picture = self.parts.picture(&proj.root);
        let running = self.parts.explain.as_ref().is_some_and(|run| {
            run.step == crate::canvas::parts_explain::Step::Running && run.saves_progress()
        });
        let progress = explain_progress_of(picture.as_deref(), proj.foreign, running);
        let root = proj.root.clone();
        cx.update_global::<ThemeStore, _>(|store, _| {
            store.update_recent_explain_progress(&root, progress);
        });
    }

    /// Moves a foreign map aside and scans the project into a new one of the
    /// person's own (`Store::start_fresh`); the open project is then read
    /// again from it.
    fn start_fresh_map(&mut self, root: &Path, cx: &mut Context<Self>) {
        let db = Store::default_path(root);
        match Store::start_fresh(&db) {
            Ok(store) => {
                drop(store);
                cx.update_global::<ThemeStore, _>(|store, _| {
                    store.update_recent_explain_progress(root, ExplainProgress::None);
                });
                // The files are the same, so the map would read as
                // unchanged: it is read again in any case.
                self.map_print.clear();
                self.reload_map(true, cx);
            }
            Err(_) => sound::play(Moment::Error),
        }
        cx.notify();
    }

    /// The person agreed to replace a broken map: und deletes it, makes
    /// a new one and opens the project.
    pub(crate) fn make_new_map(&mut self, cx: &mut Context<Self>) {
        let Some(root) = self.broken_map.take() else {
            return;
        };
        match Store::start_fresh(&Store::default_path(&root)) {
            Ok(_) => self.start_scan(root, cx),
            Err(err) => {
                sound::play(Moment::Error);
                self.error_message = Some(format!("couldn't make a new map. {err}"));
                cx.notify();
            }
        }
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

    fn on_window_activation_changed(&mut self, active: bool, cx: &mut Context<Self>) {
        if active {
            if let Some(away_since) = self.last_window_inactive_at.take() {
                if crate::clock::since(away_since) >= Duration::from_secs(15) {
                    let root = self.project.as_ref().map(|proj| proj.root.clone());
                    agent_view::refresh_agents_for_project(root, cx);
                }
            }
        } else {
            self.last_window_inactive_at = Some(crate::clock::now());
        }
    }

    pub(crate) fn agent_snapshot(&self, cx: &App) -> AgentSnapshot {
        let settings = &cx.global::<ThemeStore>().settings;
        let found = agent_view::found_agents(cx);
        let env = agent_view::agent_environment(cx);
        let in_app_working = self
            .parts
            .explain
            .as_ref()
            .is_some_and(|run| run.step == crate::canvas::parts_explain::Step::Running)
            || self
                .change_run
                .as_ref()
                .is_some_and(|run| run.step == crate::canvas::parts_explain::Step::Running);
        let now_ms = agent::now_ms();
        let recent_trail_active = self
            .agent
            .marks(now_ms, false)
            .iter()
            .any(|mark| !matches!(mark.did, AgentDid::Saved));
        let trail_connected_recently = !self.agent.rows(now_ms).is_empty();
        let live_sessions = if self.project.is_some() {
            self.live_mcp_sessions.as_slice()
        } else {
            env.live_sessions.as_slice()
        };
        resolve_agent_snapshot(
            settings,
            &AgentStatusInputs {
                found,
                antigravity_installed: env.antigravity_installed,
                mcp_configured: env.mcp_configured,
                live_sessions,
                in_app_working,
                recent_trail_active,
                trail_connected_recently,
            },
        )
    }

    fn on_agent_pill_hover(&mut self, hovered: bool, cx: &mut Context<Self>) {
        if self.agent_pill_hovered == hovered {
            return;
        }
        self.agent_pill_hovered = hovered;
        self.agent_pill_hover_gen = self.agent_pill_hover_gen.wrapping_add(1);
        if hovered && !platform::reduce_motion_enabled() {
            let snapshot = self.agent_snapshot(cx);
            if snapshot.active_state.is_colored() {
                let now = crate::clock::now();
                let ready = self.agent_last_hover_glint.is_none_or(|last| {
                    crate::clock::since(last) >= Duration::from_millis(SHINE_HOVER_COOLDOWN_MS)
                });
                if ready {
                    self.agent_shine_gen = self.agent_shine_gen.wrapping_add(1);
                    self.agent_last_hover_glint = Some(now);
                }
            }
        }
        cx.notify();
    }

    /// Maintains the 3-tier metallic shine cadence:
    /// - `Connected`: quiet 5.0s timer bumps `agent_shine_gen` for a 1-shot 850ms glint
    ///   (gated on `window_active && !reduce_motion`; 0 FPS during rest or unfocused).
    /// - `Working`: continuous 1.1s sweep owned by `render_agent_logo_animated` (timer paused).
    /// - `Ready` / `Disconnected` / `reduce_motion` / unfocused: zero timers.
    fn sync_agent_shine(
        &mut self,
        state: AgentBadgeState,
        window_active: bool,
        cx: &mut Context<Self>,
    ) {
        let reduce_motion = platform::reduce_motion_enabled();
        if state != self.agent_last_badge_state {
            if state == AgentBadgeState::Connected && window_active && !reduce_motion {
                self.agent_shine_gen = self.agent_shine_gen.wrapping_add(1);
            }
            self.agent_last_badge_state = state;
        }

        let want_timer =
            state == AgentBadgeState::Connected && window_active && !reduce_motion && !cfg!(test);
        if want_timer && !self.agent_shine_timer_active {
            self.agent_shine_timer_active = true;
            self.agent_shine_timer_gen = self.agent_shine_timer_gen.wrapping_add(1);
            let gen = self.agent_shine_timer_gen;
            cx.spawn(async move |this, cx| loop {
                cx.background_executor()
                    .timer(Duration::from_millis(SHINE_CONNECTED_CADENCE_MS))
                    .await;
                let keep_going = this.update(cx, |view, cx| {
                    if !view.agent_shine_timer_active || view.agent_shine_timer_gen != gen {
                        return false;
                    }
                    if platform::reduce_motion_enabled()
                        || view.last_window_inactive_at.is_some()
                        || view.agent_snapshot(cx).active_state != AgentBadgeState::Connected
                    {
                        view.agent_shine_timer_active = false;
                        return false;
                    }
                    view.agent_shine_gen = view.agent_shine_gen.wrapping_add(1);
                    cx.notify();
                    true
                });
                if !matches!(keep_going, Ok(true)) {
                    break;
                }
            })
            .detach();
        } else if !want_timer && self.agent_shine_timer_active {
            self.agent_shine_timer_active = false;
            self.agent_shine_timer_gen = self.agent_shine_timer_gen.wrapping_add(1);
        }
    }

    pub fn open_settings(&mut self, section: SettingsSection, cx: &mut Context<Self>) {
        let already_in_section = self.themes_open
            && !self.themes_closing
            && self.themes_popover.read(cx).active_section() == section;
        if already_in_section {
            self.close_themes(cx);
            return;
        }
        sound::play(Moment::Press);
        let snapshot = self.agent_snapshot(cx);
        self.themes_popover.update(cx, |panel, cx| {
            panel.forget_cursor();
            panel.sync_agent_snapshot(snapshot);
            panel.set_section(section, cx);
        });
        crate::cli_tool::refresh(cx);
        let project_root = self.project.as_ref().map(|proj| proj.root.clone());
        agent_view::refresh_agents_for_project(project_root, cx);
        self.themes_open = true;
        self.themes_closing = false;
        self.themes_close_gen = self.themes_close_gen.wrapping_add(1);
        self.themes_open_gen = self.themes_open_gen.wrapping_add(1);
        self.projects_open = false;
        self.projects_closing = false;
        self.projects_close_gen = self.projects_close_gen.wrapping_add(1);
        if let Some(proj) = self.project.as_mut() {
            proj.search_open = false;
            self.search_closing = false;
            self.search_close_gen = self.search_close_gen.wrapping_add(1);
        }
        cx.notify();
    }

    pub fn toggle_themes(&mut self, cx: &mut Context<Self>) {
        if self.themes_open && !self.themes_closing {
            self.close_themes(cx);
            return;
        }
        self.open_settings(SettingsSection::Themes, cx);
    }

    pub fn close_themes(&mut self, cx: &mut Context<Self>) {
        if !self.themes_open || self.themes_closing {
            return;
        }
        if platform::reduce_motion_enabled() {
            self.themes_open = false;
            self.themes_closing = false;
            cx.notify();
            return;
        }
        self.themes_closing = true;
        self.themes_close_gen = self.themes_close_gen.wrapping_add(1);
        let gen = self.themes_close_gen;
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(POPOVER_CLOSE_MS))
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
        sound::play(Moment::Press);
        self.projects_open = true;
        self.projects_closing = false;
        self.projects_close_gen = self.projects_close_gen.wrapping_add(1);
        self.projects_open_gen = self.projects_open_gen.wrapping_add(1);
        self.themes_open = false;
        self.themes_closing = false;
        self.themes_close_gen = self.themes_close_gen.wrapping_add(1);
        if let Some(proj) = self.project.as_mut() {
            proj.search_open = false;
            self.search_closing = false;
            self.search_close_gen = self.search_close_gen.wrapping_add(1);
        }
        cx.notify();
    }

    pub fn close_projects(&mut self, cx: &mut Context<Self>) {
        if !self.projects_open || self.projects_closing {
            return;
        }
        if platform::reduce_motion_enabled() {
            self.projects_open = false;
            self.projects_closing = false;
            cx.notify();
            return;
        }
        self.projects_closing = true;
        self.projects_close_gen = self.projects_close_gen.wrapping_add(1);
        let gen = self.projects_close_gen;
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(POPOVER_CLOSE_MS))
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

    fn reset_search_caret(&mut self) {
        self.search_caret_visible = true;
        self.search_caret_gen = self.search_caret_gen.wrapping_add(1);
        self.search_caret_pending = false;
    }

    pub fn toggle_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.project.as_ref().is_some_and(|p| p.search_open) && !self.search_closing {
            self.close_search(window, cx);
            return;
        }
        self.open_search(window, cx);
    }

    pub fn open_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(proj) = self.project.as_mut() else {
            return;
        };
        self.themes_open = false;
        self.themes_closing = false;
        self.themes_close_gen = self.themes_close_gen.wrapping_add(1);
        self.projects_open = false;
        self.projects_closing = false;
        self.projects_close_gen = self.projects_close_gen.wrapping_add(1);
        self.search_closing = false;
        self.search_close_gen = self.search_close_gen.wrapping_add(1);
        self.search_open_gen = self.search_open_gen.wrapping_add(1);
        sound::play(Moment::View);
        proj.search_open = true;
        proj.search_query.clear();
        proj.search_selected_idx = 0;
        self.reset_search_caret();
        window.focus(&self.search_focus);
        cx.notify();
    }

    pub fn close_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let is_open = self.project.as_ref().is_some_and(|p| p.search_open);
        if !is_open || self.search_closing {
            return;
        }
        self.reset_search_caret();
        if platform::reduce_motion_enabled() {
            if let Some(proj) = self.project.as_mut() {
                proj.search_open = false;
            }
            self.search_closing = false;
            window.focus(&self.root_focus);
            cx.notify();
            return;
        }
        self.search_closing = true;
        self.search_close_gen = self.search_close_gen.wrapping_add(1);
        let gen = self.search_close_gen;
        window.focus(&self.root_focus);
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(POPOVER_CLOSE_MS))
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
                    let count = proj
                        .search_results
                        .get(&proj.index, &proj.search_query)
                        .len();
                    if count > 0 {
                        proj.search_selected_idx = (proj.search_selected_idx + 1).min(count - 1);
                        cx.notify();
                    }
                }
                return;
            }
            "enter" => {
                let target = self.project.as_mut().and_then(|proj| {
                    let hits = proj.search_results.get(&proj.index, &proj.search_query);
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
                    self.reset_search_caret();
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
                    self.reset_search_caret();
                    cx.notify();
                }
            }
        }
    }

    /// The notice of a newer version: one sentence, what is new, and two
    /// buttons. It stays out of the way (bottom right), and "Not now" ends it
    /// for that version.
    fn render_update_notice(
        &self,
        theme: &ThemeTokens,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        use crate::updates::center::{Phase, UpdateCenter};
        let shadow_color = match theme.mode {
            ThemeMode::Light => hsla(0.6, 0.12, 0.08, 0.12),
            ThemeMode::Dark => hsla(0.0, 0.0, 0.0, 0.45),
        };
        let center = cx.try_global::<UpdateCenter>()?;
        if center.dismissed {
            return None;
        }
        let (sentence, news, buttons) = match &center.phase {
            Phase::Available(release) => {
                let mut news = crate::updates::release::whats_new(&release.notes, 4);
                if !center.installs_by_itself() {
                    news.push(
                        "und checks the file against the release's list of checksums before it installs it."
                            .to_string(),
                    );
                }
                (
                    format!("und {} is ready to install", release.version),
                    news,
                    true,
                )
            }
            Phase::Installing(version) => (
                format!("und is downloading and checking {version}"),
                Vec::new(),
                false,
            ),
            Phase::InstallFailed(said) => (said.clone(), Vec::new(), false),
            _ => return None,
        };
        let failed = matches!(center.phase, Phase::InstallFailed(_));
        let pill = |id: &'static str, label: &'static str, main: bool| {
            div()
                .id(id)
                .h(px(30.0))
                .px(px(14.0))
                .rounded_full()
                .flex()
                .items_center()
                .cursor_pointer()
                .font_family(FONT_UI_FAMILY)
                .text_size(px(13.0))
                .font_weight(if main {
                    FontWeight::BOLD
                } else {
                    FontWeight::NORMAL
                })
                .when(main, |el| {
                    el.bg(rgb(theme.text_primary))
                        .text_color(rgb(theme.popover_bg))
                })
                .when(!main, |el| {
                    el.bg(rgba(theme.control_active_bg))
                        .text_color(rgb(theme.text_primary))
                })
                .child(label)
        };
        Some(
            div()
                .id("update-notice")
                .absolute()
                .bottom(px(20.0))
                .right(px(20.0))
                .w(px(380.0))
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
                .p(px(16.0))
                .flex()
                .flex_col()
                .gap(px(10.0))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(
                    div()
                        .id("update-notice-sentence")
                        .font_family(FONT_UI_FAMILY)
                        .text_size(px(14.0))
                        .text_color(if failed {
                            rgb(theme.accent_danger)
                        } else {
                            rgb(theme.text_primary)
                        })
                        .child(sentence),
                )
                .children(news.into_iter().map(|line| {
                    div()
                        .font_family(FONT_UI_FAMILY)
                        .text_size(px(13.0))
                        .text_color(rgb(theme.text_secondary))
                        .child(line)
                }))
                .when(buttons, |el| {
                    el.child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .child(
                                pill("update-install", "Install and restart", true).on_click(
                                    cx.listener(|_, _, _, cx| {
                                        crate::sound::play(crate::sound::Moment::Select);
                                        crate::updates::center::install_now(cx);
                                    }),
                                ),
                            )
                            .child(
                                pill("update-not-now", "Not now", false).on_click(cx.listener(
                                    |_, _, _, cx| {
                                        crate::sound::play(crate::sound::Moment::Select);
                                        crate::updates::center::not_now(cx);
                                    },
                                )),
                            ),
                    )
                })
                .when(failed, |el| {
                    el.child(
                        div()
                            .flex()
                            .child(pill("update-close", "Close", false).on_click(cx.listener(
                                |_, _, _, cx| {
                                    crate::updates::center::not_now(cx);
                                },
                            ))),
                    )
                })
                .into_any_element(),
        )
    }

    /// Starts the async git-diff scan once the project finishes scanning, and
    /// returns `true` once `proj.changes.loaded` has settled.
    #[cfg(target_os = "macos")]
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
        self.agent_screen = None;
        self.error_message = None;
        self.scan_count += 1;
        let id = self.scan_count;
        let stop = Arc::new(AtomicBool::new(false));
        let bg_stop = Arc::clone(&stop);
        self.broken_map = None;
        let scanned_folder = folder.clone();
        self.scanning = Some(ScanState {
            id,
            folder_name: folder_name.clone(),
            stage_label: "looking for files".to_string(),
            fraction: 0.05,
            stop,
        });
        cx.notify();

        let shared_progress: Arc<Mutex<Option<ScanProgress>>> = Arc::new(Mutex::new(None));
        let progress_writer = Arc::clone(&shared_progress);
        let bg_folder = folder.clone();

        let working = crate::updates::busy();
        let overhead = self.agent_overhead(cx);
        let shelf = crate::canvas::screens::app_shelf();
        #[cfg(test)]
        let (hold, executor) = (
            Arc::clone(&self.hold_scans),
            cx.background_executor().clone(),
        );
        let scan_task = cx.background_executor().spawn(async move {
            let _working = working;
            #[cfg(test)]
            while hold.load(Ordering::Relaxed) {
                executor.timer(Duration::from_millis(10)).await;
            }
            let options = ScanOptions {
                root: bg_folder.clone(),
                db_path: None,
                force: false,
            };
            let report = und_core::scan::scan_until_stopped_with_shelf(
                &options,
                &move |update| {
                    if let Ok(mut guard) = progress_writer.lock() {
                        *guard = Some(update);
                    }
                },
                &bg_stop,
                shelf.as_ref(),
            )?;
            let store = Store::open(&report.db_path)?;
            let foreign = !store.is_mine();
            let from_folder = store.made_for_folder().map(str::to_string);
            let cached_map = report.is_in_cache() || store.is_in_cache();
            let cache_notice = if cached_map && store.take_cache_notice().unwrap_or(false) {
                Some(und_core::trust::CACHED_MAP_NOTICE.to_string())
            } else {
                None
            };
            let graph = store.load_graph()?;
            let files_print = store.files_print()?;
            let index = Arc::new(GraphIndex::new(graph));
            let overview = index.overview();
            let canonical_root = bg_folder.canonicalize().unwrap_or(bg_folder);
            let name = folder_display_name(&canonical_root);
            let parts = PartsPicture::from_store_with_shelf(
                &index,
                &store,
                &name,
                &canonical_root,
                shelf.as_ref(),
            );
            let out_of_date = parts
                .as_ref()
                .and_then(|p| p.features.as_ref())
                .and_then(|f| {
                    out_of_date_from_store(
                        &index,
                        &store,
                        &canonical_root,
                        &f.said.explained,
                        overhead,
                    )
                });
            Ok::<ScannedBundle, anyhow::Error>(ScannedBundle {
                name,
                parts,
                out_of_date,
                root: canonical_root,
                index,
                overview,
                node_count: report.nodes,
                edge_count: report.edges,
                elapsed_ms: report.elapsed.as_millis(),
                files_print,
                foreign,
                from_folder,
                cached_map,
                cache_notice,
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
                    let Some(scan) = view.scanning.as_mut().filter(|scan| scan.id == id) else {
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
                // A reading that was stopped, maybe followed by another
                // one, has no say any more.
                if view.scanning.as_ref().map(|scan| scan.id) != Some(id) {
                    return;
                }
                view.scanning = None;
                match result {
                    Ok(bundle) => {
                        let explain_progress =
                            explain_progress_of(bundle.parts.as_ref(), bundle.foreign, false);
                        let recent = RecentProject {
                            path: bundle.root.clone(),
                            name: bundle.name.clone(),
                            summary: bundle.index.summary_in(und_core::voice::Voice::Spoken),
                            file_count: bundle.overview.files,
                            code_file_count: bundle.overview.code_files,
                            opened_at: Some(unix_now()),
                            explain_progress,
                        };
                        cx.update_global::<ThemeStore, _>(|store, _| {
                            store.record_recent_project(recent);
                        });
                        view.pins = if bundle.cached_map {
                            Pins::default()
                        } else {
                            Pins::load(&bundle.root).unwrap_or_default()
                        };
                        view.understood = Understood::load(&bundle.root).unwrap_or_default();
                        view.file_hashes = HashMap::new();
                        view.catch_up_offer = None;
                        view.catch_up_put_off = false;
                        view.catch_up_read = false;
                        view.catch_up = None;
                        view.folder_gone = false;
                        view.foreign_fresh_asked = false;
                        view.last_save_ms = None;
                        view.map_stamp = agent::map_stamp(&bundle.root);
                        view.map_print = bundle.files_print.clone();
                        view.map_reloading = false;
                        let mut prefs = RepoPreferencesStore::load();
                        let overrides = std::mem::take(&mut view.launch_overrides);
                        // A project opens on the Map tab with the question
                        // what the person came for, unless the launch
                        // asked for a tab.
                        let asked_tab = overrides.initial_tab.is_some();
                        view.parts.open(&bundle.root, bundle.parts);
                        view.parts.set_out_of_date(bundle.out_of_date, false);
                        if let Some(run) = view.change_run.as_mut() {
                            run.stop();
                        }
                        view.change_run = None;
                        view.change_run_hash = None;
                        view.parts_code_sheet = false;
                        let mut state = ProjectState::new(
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
                        state.foreign = bundle.foreign;
                        state.from_folder = bundle.from_folder;
                        state.cached_map = bundle.cached_map;
                        state.cache_notice = bundle.cache_notice;
                        if !asked_tab {
                            state.set_tab(ActiveTab::Map);
                        }
                        view.ways_in = (!asked_tab).then(ways_view::WaysIn::new);
                        view.make_yours = None;
                        // The picture plays its own build and "ready"
                        // when it first shows; the building is there at
                        // once.
                        if view.parts.picture(&state.root).is_none() {
                            sound::play(Moment::Ready);
                        }
                        view.attach_story_views(&state, cx);
                        view.cached_proof = None;
                        view.cached_diff_proof = None;
                        view.changes_list_cache.invalidate();
                        view.expanded_neighbors = None;
                        view.show_full_file = false;
                        let initial_tab = state.active_tab;
                        view.prev_tab = initial_tab;
                        view.tab_change_gen = view.tab_change_gen.wrapping_add(1);
                        view.visual_camera = state.camera;
                        view.last_target_camera = state.camera;
                        view.camera_tween = None;
                        view.snap_territory_camera = false;
                        // Back into the folder that was open on the Stack.
                        // One that is gone is forgotten here.
                        view.stack.reopen(&state.index, &state.stack_folders);
                        view.project = Some(state);
                        view.refresh_lights();
                        view.remember_stack_folders();
                        view.refresh_cached_proof();
                        if initial_tab == ActiveTab::Quiz {
                            view.ensure_quiz_ready();
                        } else if initial_tab == ActiveTab::Changes {
                            view.refresh_changes(None, cx);
                        }
                        let opened_root = view.project.as_ref().map(|p| p.root.clone());
                        agent_view::refresh_agents_for_project(opened_root, cx);
                        view.watch_agent(cx);
                        view.refresh_catch_up(cx);
                    }
                    Err(err) if err.downcast_ref::<ScanStopped>().is_some() => {}
                    // A read-only map says what is read-only and what to do
                    // on its own. Over an open project the sentence names
                    // the other one, as below.
                    Err(err) if err.is::<und_core::trust::ReadOnlyMap>() => {
                        sound::play(Moment::Error);
                        view.error_message = Some(if view.project.is_some() {
                            format!("couldn't read {folder_name}. {err}")
                        } else {
                            err.to_string()
                        });
                    }
                    Err(err) if und_core::trust::is_broken_map(&err) => {
                        sound::play(Moment::Error);
                        // Over an open project the sentence names the
                        // other one, as below.
                        view.error_message = Some(if view.project.is_some() {
                            format!("couldn't read {folder_name}. {BROKEN_MAP_TEXT}")
                        } else {
                            BROKEN_MAP_TEXT.to_string()
                        });
                        view.broken_map = Some(scanned_folder);
                    }
                    Err(err) => {
                        sound::play(Moment::Error);
                        // Over an open project "this project" would be
                        // the open one, so the sentence names the other.
                        view.error_message = Some(if view.project.is_some() {
                            format!("couldn't read {folder_name}. {err}")
                        } else {
                            format!("couldn't read this project. {err}")
                        });
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Looks twice a second for what a coding agent did, for as long as
    /// this project is open. A new step marks its block and joins the
    /// list. The same look notices when the map's file was written by
    /// someone else (`und mcp` scans before it answers).
    ///
    /// A look only asks the file system when the trail's file and the
    /// map's file were last written, on a background thread. The window
    /// itself is woken when one of them changed, or at the moment a
    /// mark is due to go away. While no agent works it does nothing.
    ///
    /// The same watch hears of every file that is saved in the project
    /// (`crate::watch`), by a person or by an agent without hooks. A
    /// save ends the wait of a look at once: the saved file is marked,
    /// and a moment later the project is read again.
    fn watch_agent(&mut self, cx: &mut Context<Self>) {
        /// The window is also asked now and then whether the project is
        /// still open, so that the looks stop after it was closed.
        const STILL_OPEN_MS: i64 = 10_000;

        self.agent = AgentTrail::default();
        self.live_mcp_sessions.clear();
        self.agent_watch_gen = self.agent_watch_gen.wrapping_add(1);
        let watch = self.agent_watch_gen;
        self.stop_agent_watch();
        let Some(root) = self.project.as_ref().map(|proj| proj.root.clone()) else {
            return;
        };
        // One message is enough to end a wait; more of them are dropped.
        let (wake, mut woken) = futures::channel::mpsc::channel::<()>(1);
        let stopped = Arc::new(AtomicBool::new(false));
        self.agent_wake = Some((wake.clone(), stopped.clone()));
        let mut seen_map = self.map_stamp;
        let executor = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            // The file watcher lives as long as this watch: it stops
            // when the project closes or another one is opened. It is
            // started off the main thread; on Linux that walks the
            // project's folders.
            let save_watch = {
                let (root, mut wake) = (root.clone(), wake);
                cx.background_executor()
                    .spawn(async move {
                        SaveWatch::start(&root, move || {
                            let _ = wake.try_send(());
                        })
                    })
                    .await
            };
            let saved = save_watch
                .as_ref()
                .map(|watch| watch.saved.clone())
                .unwrap_or_default();
            let mut seen_trail = None;
            let mut seen_sessions_mtime = None;
            let mut session_wake_at: Option<i64> = None;
            let mut had_live_sessions = false;
            let mut after = 0;
            let mut wake_at = None;
            let mut first_look = true;
            let mut seen_gone = false;
            loop {
                let look = {
                    let (root, executor, saved) = (root.clone(), executor.clone(), saved.clone());
                    let stopped = stopped.clone();
                    cx.background_executor().spawn(async move {
                        loop {
                            if !first_look {
                                // Until the next look, or until the
                                // window has something due before that,
                                // or until a file is saved.
                                let wait = wake_at.map_or(agent::ASK_EVERY_MS as i64, |at: i64| {
                                    (at - agent::now_ms())
                                        .clamp(agent::SHORTEST_WAIT_MS, agent::ASK_EVERY_MS as i64)
                                });
                                let timer = executor.timer(Duration::from_millis(wait as u64));
                                futures::future::select(timer, woken.next()).await;
                            }
                            let now = agent::now_ms();
                            let saves = saved.take();
                            let folder_gone = !root.is_dir();
                            let trail_stamp = agent::trail_stamp(&root);
                            let map_stamp = agent::map_stamp(&root);
                            let sessions_mtime = und_core::agent_status::sessions_dir_mtime();
                            let new_events = first_look || trail_stamp != seen_trail;
                            let sessions_changed =
                                first_look || sessions_mtime != seen_sessions_mtime;
                            let session_working_due = session_wake_at.is_some_and(|at| now >= at);
                            first_look = false;
                            let due = wake_at.is_some_and(|at: i64| now >= at);
                            let check_sessions = sessions_changed
                                || session_working_due
                                || (due && had_live_sessions);
                            let news = new_events
                                || map_stamp != seen_map
                                || !saves.is_empty()
                                || folder_gone != seen_gone
                                || check_sessions;
                            if news || due || stopped.load(Ordering::Relaxed) {
                                let events = new_events.then(|| agent::ask_trail(&root, after));
                                let live_sessions = check_sessions.then(|| {
                                    und_core::agent_status::read_live_sessions(
                                        Some(&root),
                                        und_core::agent_status::now_epoch_ms(),
                                    )
                                });
                                return (
                                    events,
                                    trail_stamp,
                                    map_stamp,
                                    saves,
                                    folder_gone,
                                    live_sessions,
                                    sessions_mtime,
                                    woken,
                                );
                            }
                        }
                    })
                };
                let (
                    events,
                    trail_stamp,
                    map_stamp,
                    saves,
                    folder_gone,
                    live_sessions,
                    sessions_mtime,
                    back,
                ) = look.await;
                woken = back;
                seen_gone = folder_gone;
                seen_trail = trail_stamp;
                seen_sessions_mtime = sessions_mtime;
                first_look = false;
                let next = this.update(cx, |view, cx| {
                    if view.agent_watch_gen != watch || view.project.is_none() {
                        return None;
                    }
                    if folder_gone != view.folder_gone {
                        view.folder_was_lost(folder_gone, cx);
                    }
                    let now = agent::now_ms();
                    let fades = !platform::reduce_motion_enabled();
                    if let Some(events) = events {
                        view.agent.take(events, now);
                    }
                    if let Some(newest) = saves.iter().map(|save| save.at_ms).max() {
                        view.last_save_ms = Some(newest);
                    }
                    view.agent.take_saves(saves, now);
                    let edited = view.agent.rescan_due(now);
                    if edited || (map_stamp.is_some() && map_stamp != view.map_stamp) {
                        view.reload_map(edited, cx);
                    }
                    let mut notify = view.agent.changed(now, fades);
                    if let Some(sessions) = live_sessions {
                        if sessions != view.live_mcp_sessions {
                            view.live_mcp_sessions = sessions;
                            notify = true;
                        }
                    }
                    if notify {
                        cx.notify();
                    }
                    let next_session_wake = view
                        .live_mcp_sessions
                        .iter()
                        .filter(|s| s.working_now)
                        .map(|s| {
                            s.session
                                .last_seen_ms
                                .saturating_add(und_core::agent_status::WORKING_WINDOW_MS)
                                .saturating_add(50)
                        })
                        .min();
                    let still_open = now + STILL_OPEN_MS;
                    let wake_at = view
                        .agent
                        .next_change(now, fades)
                        .into_iter()
                        .chain(next_session_wake)
                        .fold(still_open, i64::min);
                    Some((
                        view.agent.last_id,
                        wake_at,
                        view.map_stamp,
                        next_session_wake,
                        !view.live_mcp_sessions.is_empty(),
                    ))
                });
                let Ok(Some((last_id, at, map, next_session_wake, has_live))) = next else {
                    break;
                };
                (after, wake_at, seen_map, session_wake_at, had_live_sessions) =
                    (last_id, Some(at), map, next_session_wake, has_live);
            }
            drop(save_watch);
            if std::env::var_os("UND_WATCH_LOG").is_some() {
                eprintln!("watch: stopped");
            }
        })
        .detach();
    }

    /// Ends the watch of the project that was open: its wait ends at
    /// once, it sees that it is no longer wanted, and its file watcher
    /// stops.
    fn stop_agent_watch(&mut self) {
        if let Some((mut wake, stopped)) = self.agent_wake.take() {
            stopped.store(true, Ordering::Relaxed);
            let _ = wake.try_send(());
        }
    }

    /// The folder of the open project went away (moved, renamed or
    /// deleted), or came back. The window says so above the project, the
    /// Changes tab says so instead of asking for Git, and Esc or the
    /// button goes back to the projects.
    fn folder_was_lost(&mut self, gone: bool, cx: &mut Context<Self>) {
        self.folder_gone = gone;
        if gone {
            sound::play(Moment::Error);
        }
        self.changes_follow(cx);
        cx.notify();
    }

    /// `UND_WATCH_LOG=1`: says how long after the last save something
    /// was shown.
    fn log_after_save(&self, shown: &str) {
        if let Some(saved) = self.last_save_ms {
            if std::env::var_os("UND_WATCH_LOG").is_some() {
                eprintln!(
                    "watch: {shown} {} ms after the save",
                    agent::now_ms() - saved
                );
            }
        }
    }

    /// Token overhead of the currently chosen agent, for `update_estimate`.
    pub(super) fn agent_overhead(&self, cx: &Context<Self>) -> usize {
        let found = agent_view::found_agents(cx).unwrap_or(&[]);
        let chosen = crate::theme::chosen_agent(&cx.global::<ThemeStore>().settings, found);
        agent_overhead(chosen.as_ref())
    }

    /// Wall clock in Unix milliseconds for `should_auto_update` (injectable
    /// in tests).
    pub(super) fn auto_update_now_ms(&self) -> i64 {
        #[cfg(test)]
        if let Some(now) = self.test_now_ms {
            return now;
        }
        agent::now_ms()
    }

    /// Reads the project again while it is open, so that a file the
    /// agent made gets a block and an edited file its new size and
    /// links. With `scan_first` the files are scanned (only changed
    /// files are read); without it only the map's file is loaded, for a
    /// scan somebody else just did. The picture is built anew only when
    /// a file really differs.
    fn reload_map(&mut self, scan_first: bool, cx: &mut Context<Self>) {
        let Some(root) = self.project.as_ref().map(|proj| proj.root.clone()) else {
            return;
        };
        if self.map_reloading {
            // One at a time. An edit asks again a moment later; a map
            // written by someone else is seen again at the next look.
            if scan_first {
                self.agent.rescan_soon(agent::now_ms());
            }
            return;
        }
        self.map_reloading = true;
        let known_print = self.map_print.clone();
        let bg_root = root.clone();
        let overhead = self.agent_overhead(cx);
        let shelf = crate::canvas::screens::app_shelf();
        // No update starts while the map is scanned again.
        let working = scan_first.then(crate::updates::busy);
        let task = cx.background_executor().spawn(async move {
            let _working = working;
            let read = || -> anyhow::Result<MapReload> {
                let store = if scan_first {
                    let opts = ScanOptions {
                        root: bg_root.clone(),
                        db_path: None,
                        force: false,
                    };
                    let report = match shelf.as_ref() {
                        Some(s) => und_core::scan::scan_with_shelf(&opts, s)?,
                        None => scan(&opts)?,
                    };
                    Store::open(&report.db_path)?
                } else {
                    Store::open_for_project(&bg_root)?
                };
                let files_print = store.files_print()?;
                if files_print == known_print {
                    return Ok(MapReload::Same);
                }
                let foreign = !store.is_mine();
                let from_folder = store.made_for_folder().map(str::to_string);
                let cached_map = store.is_in_cache();
                let cache_notice = if cached_map && store.take_cache_notice().unwrap_or(false) {
                    Some(und_core::trust::CACHED_MAP_NOTICE.to_string())
                } else {
                    None
                };
                let graph = store.load_graph()?;
                let (node_count, edge_count) = (graph.nodes.len(), graph.edges.len());
                let index = Arc::new(GraphIndex::new(graph));
                let name = folder_display_name(&bg_root);
                let parts = PartsPicture::from_store_with_shelf(
                    &index,
                    &store,
                    &name,
                    &bg_root,
                    shelf.as_ref(),
                );
                let out_of_date = parts
                    .as_ref()
                    .and_then(|p| p.features.as_ref())
                    .and_then(|f| {
                        out_of_date_from_store(
                            &index,
                            &store,
                            &bg_root,
                            &f.said.explained,
                            overhead,
                        )
                    });
                Ok(MapReload::Changed {
                    parts: parts.map(Box::new),
                    out_of_date,
                    overview: Box::new(index.overview()),
                    index,
                    node_count,
                    edge_count,
                    files_print,
                    foreign,
                    from_folder,
                    cached_map,
                    cache_notice,
                })
            };
            let reload = read();
            (reload, agent::map_stamp(&bg_root))
        });
        cx.spawn(async move |this, cx| {
            let (reload, stamp) = task.await;
            let _ = this.update(cx, |view, cx| {
                view.map_reloading = false;
                if view.project.as_ref().is_none_or(|proj| proj.root != root) {
                    return;
                }
                // Also for a map that could not be read: it is read again
                // when its file changes, not at every look.
                view.map_stamp = stamp;
                let Ok(MapReload::Changed {
                    index,
                    overview,
                    node_count,
                    edge_count,
                    files_print,
                    foreign,
                    from_folder,
                    cached_map,
                    cache_notice,
                    parts,
                    out_of_date,
                }) = reload
                else {
                    // The map is as it was, but a saved file that is
                    // not on the map (a text file) is a change too.
                    if scan_first {
                        view.changes_follow(cx);
                    }
                    return;
                };
                // `und pin` on the command line may have changed the pins.
                if cached_map {
                    view.pins = Pins::default();
                } else if let Ok(pins) = Pins::load(&root) {
                    view.pins = pins;
                }
                view.map_print = files_print;
                view.parts.read_again(&root, parts.map(|parts| *parts));
                view.parts.set_out_of_date(out_of_date, true);
                if let Some(proj) = view.project.as_mut() {
                    // A selected file that is gone is selected no more.
                    let gone = proj
                        .selected_file_id
                        .as_deref()
                        .is_some_and(|id| index.node_index(id).is_none());
                    if gone {
                        proj.selected_file_id = None;
                    }
                    proj.index = index;
                    proj.overview = *overview;
                    proj.node_count = node_count;
                    proj.edge_count = edge_count;
                    proj.foreign = foreign;
                    proj.from_folder = from_folder;
                    proj.cached_map = cached_map;
                    if !cached_map {
                        proj.cache_notice = None;
                    } else if cache_notice.is_some() {
                        proj.cache_notice = cache_notice;
                    }
                }
                view.sync_recent_explain_progress(cx);
                if !foreign {
                    view.foreign_fresh_asked = false;
                }
                // An open folder that is gone falls back to one that is
                // still there, and that is what is saved.
                if let Some(proj) = view.project.as_ref() {
                    let index = Arc::clone(&proj.index);
                    view.stack.map_read_again(&index);
                    view.remember_stack_folders();
                }
                if let Ok(understood) = Understood::load(&root) {
                    view.understood = understood;
                }
                view.refresh_lights();
                if view.parts.shows_lights() {
                    view.play_lights_sound();
                }
                view.cached_proof = None;
                view.cached_diff_proof = None;
                view.changes_list_cache.invalidate();
                if let (Some(proj), Some(run)) = (view.project.as_ref(), view.catch_up.as_mut()) {
                    if run.quiz.is_current_answered() {
                        if let catchup::Page::Question(number) = run.page() {
                            run.cached_proof = run.tour.questions.get(number).and_then(|asked| {
                                crate::views::quiz_sheet::build_quiz_code_proof(
                                    &proj.root,
                                    &proj.index,
                                    &asked.question,
                                )
                            });
                        }
                    }
                }
                view.refresh_cached_proof();
                view.log_after_save("the map was read again");
                view.changes_follow(cx);
                // A file differs: a mark may now say "Changed since you
                // understood it", and there may be more to catch up with.
                view.refresh_catch_up(cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// Reads what there is to catch up with, and the content hash of
    /// each file for the marks, off the main thread.
    fn refresh_catch_up(&mut self, cx: &mut Context<Self>) {
        let Some(proj) = self.project.as_ref() else {
            return;
        };
        let (root, index) = (proj.root.clone(), Arc::clone(&proj.index));
        let understood = self.understood.clone();
        let task = cx.background_executor().spawn({
            let root = root.clone();
            async move { catchup::read_news(&root, &index, &understood) }
        });
        cx.spawn(async move |this, cx| {
            let news = task.await;
            let _ = this.update(cx, |view, cx| {
                if view.project.as_ref().is_none_or(|proj| proj.root != root) {
                    return;
                }
                view.file_hashes = news.hashes;
                view.catch_up_commit = news.commit;
                view.catch_up_read = true;
                // More to catch up with than was put off: it is offered again.
                let grew = news.offer.as_ref().map(|offer| offer.up_to_event)
                    > view.catch_up_offer.as_ref().map(|offer| offer.up_to_event);
                if grew && view.catch_up_offer.is_some() {
                    view.catch_up_put_off = false;
                }
                view.catch_up_offer = news.offer;
                cx.notify();
            });
        })
        .detach();
    }

    /// Starts the catch-up that is offered. It takes the place of the Map.
    fn start_catch_up(&mut self, cx: &mut Context<Self>) {
        let (Some(proj), Some(tour)) = (self.project.as_mut(), self.catch_up_offer.clone()) else {
            return;
        };
        proj.clear_selection();
        self.cached_proof = None;
        self.expanded_neighbors = None;
        self.list_keys = false;
        self.stack.cursor = None;
        self.catch_up = Some(CatchUpRun::start(tour, &proj.index));
        sound::play(Moment::View);
        self.catch_up_page_changed(cx);
    }

    /// Leaves the catch-up. Left before its end, it is offered again.
    fn leave_catch_up(&mut self, cx: &mut Context<Self>) {
        if self.catch_up.take().is_some() {
            self.stack.look_at(None);
            cx.notify();
        }
    }

    /// After a step of the catch-up. At its end, und remembers that the
    /// person caught up to here, so that the same changes are not
    /// offered again.
    fn catch_up_page_changed(&mut self, cx: &mut Context<Self>) {
        let Some(run) = self.catch_up.as_ref() else {
            return;
        };
        let caught_up =
            run.page() == catchup::Page::End && self.understood.seen_event < run.tour.up_to_event;
        if caught_up {
            self.understood
                .caught_up(run.tour.up_to_event, self.catch_up_commit.clone());
            self.catch_up_offer = None;
            self.catch_up_put_off = false;
            self.save_understood();
        }
        cx.notify();
    }

    /// An answer in the catch-up. A right one marks the file the
    /// question is about "You know this", with the file as it is now.
    fn answer_catch_up(&mut self, choice: usize, cx: &mut Context<Self>) {
        let (Some(proj), Some(run)) = (self.project.as_ref(), self.catch_up.as_mut()) else {
            return;
        };
        let Some(answer) = run.answer(&proj.index, choice) else {
            sound::play(Moment::Cannot);
            return;
        };
        if let catchup::Page::Question(number) = run.page() {
            run.cached_proof = run.tour.questions.get(number).and_then(|asked| {
                crate::views::quiz_sheet::build_quiz_code_proof(
                    &proj.root,
                    &proj.index,
                    &asked.question,
                )
            });
        }
        sound::play(Moment::Press);
        if let Some(file) = answer {
            if let Some(hash) = self.file_hashes.get(&file) {
                self.understood.know(&file, hash);
                self.save_understood();
            }
        }
        cx.notify();
    }

    fn save_understood(&mut self) {
        let Some(proj) = self.project.as_mut() else {
            return;
        };
        if let Err(err) = self.understood.save(&proj.root) {
            proj.notice_message = Some(format!("couldn't save what you know. {err}"));
        }
    }

    /// The catch-up's keys: the left and right arrows step, A to D (or
    /// 1 to 4) answer, Enter goes on.
    fn handle_catch_up_key(&mut self, key: &str, cx: &mut Context<Self>) {
        let (Some(proj), Some(run)) = (self.project.as_ref(), self.catch_up.as_mut()) else {
            return;
        };
        let asks = matches!(run.page(), catchup::Page::Question(_));
        let picked = match key {
            "1" | "a" => Some(0),
            "2" | "b" => Some(1),
            "3" | "c" => Some(2),
            "4" | "d" => Some(3),
            _ => None,
        };
        match (key, picked) {
            ("right" | "space" | "enter", _) => {
                if run.page() == catchup::Page::End {
                    sound::play(Moment::WalkDone);
                    self.leave_catch_up(cx);
                } else if run.next(&proj.index) {
                    sound::play(Moment::WalkStep);
                    self.catch_up_page_changed(cx);
                } else {
                    sound::play(Moment::Cannot);
                }
            }
            ("left", _) => {
                if run.back() {
                    sound::play(Moment::WalkStep);
                    cx.notify();
                } else {
                    sound::play(Moment::Cannot);
                }
            }
            (_, Some(choice)) if asks => self.answer_catch_up(choice, cx),
            _ => {}
        }
    }

    /// Loads stored `ProjectStory`, `Explained`, and user own-words sentences
    /// for `project` to build a rich full-canvas Story state.
    fn build_story_state_for(&self, project: &ProjectState) -> StoryState {
        let explained = self
            .parts
            .picture(&project.root)
            .and_then(|pic| pic.features.as_ref().map(|f| f.said.explained.clone()));
        let stored_story = und_core::store::Store::open_for_project(&project.root)
            .ok()
            .and_then(|store| und_core::explain::project_story_of(&store).ok().flatten())
            .or_else(|| {
                explained
                    .as_ref()
                    .map(und_core::explain::Explained::synthesize_story)
            });
        let own_words: Vec<(String, String)> = explained
            .as_ref()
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
            explained.as_ref(),
            &own_words,
            project.elapsed_ms,
        )
    }

    /// Rebuilds the active Story beats from the latest stored `ProjectStory`
    /// and `Explained` data (called when an Explain run completes or saves).
    pub(super) fn refresh_story_from_store(&mut self, cx: &mut Context<Self>) {
        let Some(proj) = self.project.as_ref() else {
            return;
        };
        let mut next_state = self.build_story_state_for(proj);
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

    fn attach_story_views(&mut self, project: &ProjectState, cx: &mut Context<Self>) {
        let mut initial_state = self.build_story_state_for(project);
        if let Ok(step_str) = std::env::var("UND_STORY_STEP") {
            if let Ok(step_num) = step_str.trim().parse::<usize>() {
                if step_num >= 1 {
                    initial_state.go_to_step(step_num.saturating_sub(1));
                }
            }
        }
        let ask_history = und_core::store::Store::open_for_project(&project.root)
            .ok()
            .and_then(|store| und_core::explain::ask_answers_of(&store).ok())
            .unwrap_or_default();
        self.ask_bar.reset_for_project(ask_history);
        self.ask_closing = false;
        self.ask_close_gen = self.ask_close_gen.wrapping_add(1);
        self.story_enter_gen = self.story_enter_gen.wrapping_add(1);
        self.story_picked_block = None;
        self.show_walk_code = false;
        self.last_walk_stage = None;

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
                if this.ask_bar.open && !this.ask_closing {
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

    /// Switches to the Map tab and starts walking `feature_key` in layered
    /// conceptual stage mode (`show_walk_code = false`).
    fn walk_feature_by_key(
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
        self.show_walk_code = false;
        if let Some(idx) = feat_idx {
            if self.parts.start_walk(idx) {
                sound::play(Moment::View);
            }
        }
        window.focus(&self.root_focus);
        cx.notify();
    }

    /// Opens the floating code-verified Ask bar, optionally pre-seeding a question.
    fn open_ask_bar(&mut self, seed: Option<&str>, window: &mut Window, cx: &mut Context<Self>) {
        let was_open = self.ask_bar.open && !self.ask_closing;
        self.ask_closing = false;
        self.ask_close_gen = self.ask_close_gen.wrapping_add(1);
        if !was_open {
            self.ask_open_gen = self.ask_open_gen.wrapping_add(1);
        }
        self.ask_bar.open_with_seed(seed);
        window.focus(&self.ask_focus);
        sound::play(Moment::Select);
        cx.notify();
    }

    /// Closes the floating Ask bar with a smooth exit transition (instant under
    /// Motion: Less) and restores window focus.
    fn close_ask_bar(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.ask_bar.open || self.ask_closing {
            return;
        }
        window.focus(&self.root_focus);
        sound::play(Moment::View);
        if platform::reduce_motion_enabled() {
            self.ask_bar.open = false;
            self.ask_closing = false;
            self.ask_bar.error = None;
            cx.notify();
            return;
        }
        self.ask_closing = true;
        self.ask_close_gen = self.ask_close_gen.wrapping_add(1);
        let gen = self.ask_close_gen;
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(POPOVER_CLOSE_MS))
                .await;
            let _ = this.update(cx, |view, cx| {
                if view.ask_closing && view.ask_close_gen == gen {
                    view.ask_bar.open = false;
                    view.ask_closing = false;
                    view.ask_bar.error = None;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Handles typing, Backspace, Enter (submit), and Escape (close) inside the Ask input.
    fn handle_ask_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.ask_bar.open {
            return;
        }
        if event.keystroke.modifiers.platform || event.keystroke.modifiers.control {
            return;
        }
        let key = event.keystroke.key.as_str();
        match key {
            "escape" => {
                cx.stop_propagation();
                self.close_ask_bar(window, cx);
            }
            "enter" => {
                cx.stop_propagation();
                self.submit_ask_question(cx);
            }
            "backspace" => {
                cx.stop_propagation();
                if self.ask_bar.pop_char() {
                    cx.notify();
                }
            }
            "space" => {
                cx.stop_propagation();
                self.ask_bar.push_char(' ');
                cx.notify();
            }
            _ => {
                if let Some(text) = &event.keystroke.key_char {
                    let mut pushed = false;
                    for ch in text.chars() {
                        if !ch.is_control() {
                            self.ask_bar.push_char(ch);
                            pushed = true;
                        }
                    }
                    if pushed {
                        cx.stop_propagation();
                        cx.notify();
                    }
                }
            }
        }
    }

    /// Focuses the 3D scene onto the first verified anchor of an `AskAnswer`.
    pub(super) fn focus_ask_answer(
        &mut self,
        answer: &und_core::explain::AskAnswer,
        cx: &mut Context<Self>,
    ) {
        let Some(proj) = self.project.as_ref() else {
            return;
        };
        let Some(picture) = self.parts.picture(&proj.root) else {
            return;
        };
        let (scene, words) = self.parts.active_scene_and_words(&picture);
        for anchor in &answer.anchors {
            if let Some(node_id) = anchor.node.as_deref() {
                let file_id = node_id.split('#').next().unwrap_or(node_id);
                if let Some(target) = focus_target_for_file(scene, words, &proj.index, file_id) {
                    match target {
                        FocusTarget::Block(b) => {
                            self.parts.selected =
                                Some(crate::canvas::parts_frame::Target::Block(b));
                            cx.notify();
                            return;
                        }
                        FocusTarget::Slab(s) => {
                            if let Some(first_block) = scene
                                .grounds
                                .get(s.ground)
                                .and_then(|g| g.slabs.get(s.slab))
                                .and_then(|slab| (!slab.blocks.is_empty()).then_some(0))
                            {
                                self.parts.selected =
                                    Some(crate::canvas::parts_frame::Target::Block(
                                        und_core::layout_parts::BlockRef {
                                            ground: s.ground,
                                            slab: s.slab,
                                            block: first_block,
                                        },
                                    ));
                                cx.notify();
                                return;
                            }
                        }
                        FocusTarget::Ground(g) => {
                            self.parts.selected =
                                Some(crate::canvas::parts_frame::Target::Feature(g));
                            cx.notify();
                            return;
                        }
                    }
                }
            }
        }
    }

    /// Navigates to a clicked verified `AskAnchor` (walks its feature or opens its code).
    fn activate_ask_anchor(
        &mut self,
        anchor: und_core::explain::AskAnchor,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(node_id) = anchor.node.as_deref() {
            let file_id = node_id.split('#').next().unwrap_or(node_id).to_string();
            self.jump_to_file(file_id, window, cx);
            return;
        }
        if let Some(feature_key) = anchor.feature.as_deref() {
            self.walk_feature_by_key(feature_key, window, cx);
        }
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
        let explained = picture.features.as_ref().map(|f| &f.said.explained);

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
                    line: 1,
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
                    line: 1,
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

    /// Renders the top-right floating Ask trigger pill or expanded Ask bar.
    fn render_ask_overlay(
        &self,
        theme: &ThemeTokens,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let proj = self.project.as_ref()?;
        let explained = self
            .parts
            .picture(&proj.root)
            .and_then(|pic| pic.features.as_ref().map(|f| f.said.explained.clone()));
        if !self.ask_bar.open {
            let weak_open = cx.weak_entity();
            return Some(render_ask_trigger(
                theme,
                Rc::new(move |window, cx| {
                    let _ = weak_open.update(cx, |this, cx| {
                        this.open_ask_bar(None, window, cx);
                    });
                }),
            ));
        }

        let (
            weak_close,
            weak_submit,
            weak_stop,
            weak_key,
            weak_anchor,
            weak_walk,
            weak_code,
            weak_hist,
            weak_suggest,
            weak_settings,
        ) = (
            cx.weak_entity(),
            cx.weak_entity(),
            cx.weak_entity(),
            cx.weak_entity(),
            cx.weak_entity(),
            cx.weak_entity(),
            cx.weak_entity(),
            cx.weak_entity(),
            cx.weak_entity(),
            cx.weak_entity(),
        );

        Some(render_ask_bar(
            AskBarProps {
                state: &self.ask_bar,
                focus_handle: &self.ask_focus,
                index: &proj.index,
                explained: explained.as_ref(),
                project_name: &proj.name,
                open_gen: self.ask_open_gen,
                closing: self.ask_closing,
                theme,
            },
            AskBarActions {
                on_close: Rc::new(move |window, cx| {
                    let _ = weak_close.update(cx, |this, cx| this.close_ask_bar(window, cx));
                }),
                on_submit: Rc::new(move |_window, cx| {
                    let _ = weak_submit.update(cx, |this, cx| this.submit_ask_question(cx));
                }),
                on_stop: Rc::new(move |_window, cx| {
                    let _ = weak_stop.update(cx, |this, cx| {
                        this.ask_bar.cancel_running();
                        cx.notify();
                    });
                }),
                on_key_down: Rc::new(move |event, window, cx| {
                    let _ = weak_key.update(cx, |this, cx| {
                        this.handle_ask_key_down(event, window, cx);
                    });
                }),
                on_click_anchor: Rc::new(move |anchor, window, cx| {
                    let _ = weak_anchor.update(cx, |this, cx| {
                        this.activate_ask_anchor(anchor.clone(), window, cx);
                    });
                }),
                on_walk_answer: Rc::new(move |window, cx| {
                    let _ = weak_walk.update(cx, |this, cx| {
                        let feat_key = this
                            .ask_bar
                            .active_answer
                            .as_ref()
                            .and_then(|a| a.anchors.iter().find_map(|an| an.feature.clone()));
                        if let Some(key) = feat_key {
                            this.walk_feature_by_key(&key, window, cx);
                        }
                    });
                }),
                on_show_code: Rc::new(move |window, cx| {
                    let _ = weak_code.update(cx, |this, cx| {
                        let anchor =
                            this.ask_bar.active_answer.as_ref().and_then(|a| {
                                a.anchors.iter().find(|an| an.node.is_some()).cloned()
                            });
                        if let Some(anchor) = anchor {
                            this.activate_ask_anchor(anchor, window, cx);
                        }
                    });
                }),
                on_select_history: Rc::new(move |idx, _window, cx| {
                    let _ = weak_hist.update(cx, |this, cx| {
                        this.ask_bar.select_history(idx);
                        if let Some(ans) = this.ask_bar.active_answer.clone() {
                            this.focus_ask_answer(&ans, cx);
                        }
                        cx.notify();
                    });
                }),
                on_pick_suggestion: Rc::new(move |prompt, window, cx| {
                    let _ = weak_suggest.update(cx, |this, cx| {
                        this.ask_bar.query = prompt;
                        window.focus(&this.ask_focus);
                        this.submit_ask_question(cx);
                    });
                }),
                on_open_agent_settings: Rc::new(move |window, cx| {
                    let _ = weak_settings.update(cx, |this, cx| {
                        this.close_ask_bar(window, cx);
                        this.open_settings(SettingsSection::Agents, cx);
                    });
                }),
            },
        ))
    }

    /// Synchronizes Walkthrough stage card entrance and gliding stage switch
    /// animation state before `render_map_workspace` borrows `self.project`.
    fn sync_walk_stage_anim(&mut self) {
        if let (Some(way), Some(follow)) = (self.parts.way(), self.parts.follow) {
            if let crate::canvas::parts_follow::WaySource::Feature(feat_id) = &way.source {
                if way.has_stages() {
                    if let Some((stage_idx, _)) = way.stage_for_stop(follow.stop) {
                        match self.last_walk_stage.as_ref() {
                            None => {
                                self.walk_card_enter_gen = self.walk_card_enter_gen.wrapping_add(1);
                                self.walk_stage_gen = 0;
                                self.last_walk_stage = Some((feat_id.clone(), stage_idx));
                            }
                            Some((prev_feat, _)) if prev_feat != feat_id => {
                                self.walk_card_enter_gen = self.walk_card_enter_gen.wrapping_add(1);
                                self.walk_stage_gen = 0;
                                self.last_walk_stage = Some((feat_id.clone(), stage_idx));
                            }
                            Some((_, prev_stage)) if *prev_stage != stage_idx => {
                                self.walk_stage_slide_dir =
                                    if stage_idx > *prev_stage { 1.0 } else { -1.0 };
                                self.walk_stage_gen = self.walk_stage_gen.wrapping_add(1);
                                self.last_walk_stage = Some((feat_id.clone(), stage_idx));
                            }
                            _ => {}
                        }
                        let (prev_idx, change_gen) = self
                            .walk_stage_switch
                            .sync("walk-stage-switch", Some(stage_idx));
                        self.walk_stage_glide_prev = prev_idx;
                        self.walk_stage_glide_gen = change_gen;
                        return;
                    }
                }
            }
        }
        self.last_walk_stage = None;
    }

    /// Renders the layered `How it works` conceptual Stage HUD + `Show code` toggle
    /// when walking a feature, or a compact `feature.about` hover card on Map.
    fn render_walk_stage_or_about_hud(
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

                let show_code = self.show_walk_code;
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

                let prev_stage_idx = self.walk_stage_glide_prev;
                let stage_switch_gen = self.walk_stage_glide_gen;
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
                        this.show_walk_code = !this.show_walk_code;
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

                let stage_copy_el = if self.walk_stage_gen > 0 && !platform::reduce_motion_enabled()
                {
                    let slide_x = self.walk_stage_slide_dir * 5.0;
                    let anim_id =
                        SharedString::from(format!("walk-stage-reveal-{}", self.walk_stage_gen));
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
                let enter_id =
                    SharedString::from(format!("walk-stage-enter-{}", self.walk_card_enter_gen));
                return Some(
                    card.with_animation(enter_id, ease_out_anim(SHEET_TRANSITION_MS), |el, t| {
                        el.top(px(lerp(10.0, 0.0, t))).opacity(t)
                    })
                    .into_any_element(),
                );
            }
        }

        // 2. Map feature hover/selection: show verified `feature.about` in a crisp floating pill.
        if self.parts.follow.is_none() && self.parts.shows_by_feature() && !self.ask_bar.open {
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

    fn return_to_welcome(&mut self, cx: &mut Context<Self>) {
        self.project = None;
        self.agent_screen = None;
        // Leaving the project stops its agent.
        self.stop_explain();
        self.ways_in = None;
        self.make_yours = None;
        self.parts_code_sheet = false;
        self.live_mcp_sessions.clear();
        self.stop_agent_watch();
        self.story_state = None;
        self.story_sheet = None;
        self._story_sub = None;
        self.story_picked_block = None;
        self.ask_bar.reset_for_project(Vec::new());
        self.ask_closing = false;
        self.ask_close_gen = self.ask_close_gen.wrapping_add(1);
        self.show_walk_code = false;
        self.last_walk_stage = None;
        self.cached_proof = None;
        self.cached_diff_proof = None;
        self.changes_list_cache.invalidate();
        self.reset_search_caret();
        self.snap_territory_camera = false;
        self.expanded_neighbors = None;
        self.show_full_file = false;
        self.error_message = None;
        self.broken_map = None;
        self.folder_gone = false;
        self.foreign_fresh_asked = false;
        self.last_save_ms = None;
        self.welcome_selected = None;
        self.load_welcome_stack(cx);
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

    fn ensure_cached_diff_proof(&mut self) {
        let Some(proj) = &self.project else {
            self.cached_diff_proof = None;
            return;
        };
        let Some(impact) = proj.changes.impact.as_ref() else {
            self.cached_diff_proof = None;
            return;
        };
        let Some(selected) = proj
            .changes
            .selected_file
            .as_deref()
            .and_then(|sel| impact.changed.iter().find(|f| f.path == sel))
        else {
            self.cached_diff_proof = None;
            return;
        };
        let fingerprint = diff_fingerprint(impact, selected);
        if self.cached_diff_proof.as_ref().is_some_and(|c| {
            c.file_path == selected.path
                && c.changes_gen == self.changes_gen
                && c.diff_hash == fingerprint
        }) {
            return;
        }
        self.cached_diff_proof = Some(CachedDiffProof::build(
            &proj.root,
            &proj.index,
            impact,
            selected,
            self.changes_gen,
            fingerprint,
        ));
    }

    fn activate_territory_card(&mut self, card: TerritoryCard, cx: &mut Context<Self>) {
        let Some(proj) = self.project.as_mut() else {
            return;
        };
        let prev_sel = proj.selected_file_id.clone();
        proj.activate_card(&card);
        proj.notice_message = None;
        self.parts_code_sheet = false;
        if proj.selected_file_id != prev_sel {
            sound::play(Moment::Select);
            self.sheet_anim_gen = self.sheet_anim_gen.wrapping_add(1);
        }
        self.refresh_cached_proof();
        cx.notify();
    }

    fn jump_to_file(&mut self, file_id: String, window: &mut Window, cx: &mut Context<Self>) {
        self.agent_screen = None;
        let old_tab = self
            .project
            .as_ref()
            .map(|p| p.active_tab)
            .unwrap_or(ActiveTab::Map);
        let prev_sel = self
            .project
            .as_ref()
            .and_then(|p| p.selected_file_id.clone());

        let mut missing_in_map = false;
        let mut selected_after: Option<String> = None;
        if let Some(proj) = self.project.as_mut() {
            proj.search_open = false;
            if proj.index.node_index(&file_id).is_some() {
                proj.jump_to_file(&file_id);
                proj.notice_message = None;
                selected_after = proj.selected_file_id.clone();
            } else {
                proj.set_tab(ActiveTab::Map);
                proj.clear_selection();
                proj.notice_message = Some(format!(
                    "couldn't show {file_id} on the map — it isn't in this project anymore"
                ));
                missing_in_map = true;
            }
        }

        // If the 3D Stack is drilled into an unrelated folder that hides the
        // jumped-to file, step back out until its block is visible and selected.
        if let (Some(proj), Some(target_id)) = (self.project.as_ref(), selected_after.as_deref()) {
            let mut backed_out = false;
            while self.stack.opened_folder().is_some() {
                let scene = self.stack.scene_for(&proj.root, &proj.index);
                if block_of(&scene, &proj.index, target_id).is_some() {
                    break;
                }
                self.stack.close_folder();
                backed_out = true;
            }
            if backed_out {
                self.remember_stack_folders();
            }
        }

        self.search_closing = false;
        self.ways_in = None;
        let showing_parts = self.shows_parts();
        self.parts_code_sheet = !missing_in_map && showing_parts;
        if !missing_in_map && showing_parts {
            let target_id = selected_after.as_deref().unwrap_or(file_id.as_str());
            self.parts.select_file(target_id);
        }
        if self.catch_up.take().is_some() {
            self.stack.look_at(None);
        }
        if old_tab != ActiveTab::Map {
            self.prev_tab = old_tab;
            self.tab_change_gen = self.tab_change_gen.wrapping_add(1);
        }
        if !missing_in_map && prev_sel.as_deref() != selected_after.as_deref() {
            sound::play(Moment::Select);
            self.sheet_anim_gen = self.sheet_anim_gen.wrapping_add(1);
        }
        self.refresh_cached_proof();
        if !missing_in_map {
            let missing_on_disk = self
                .cached_proof
                .as_ref()
                .is_none_or(|proof| proof.read_error.is_some());
            if missing_on_disk {
                if let Some(proj) = self.project.as_mut() {
                    let display = selected_after.as_deref().unwrap_or(file_id.as_str());
                    proj.notice_message = Some(format!(
                        "couldn't read {display} — it isn't on disk anymore"
                    ));
                }
            }
        }
        window.focus(&self.root_focus);
        cx.notify();
    }

    fn open_project_file(&mut self, relative_path: &str, line: u32, cx: &mut Context<Self>) {
        let Some(proj) = self.project.as_mut() else {
            return;
        };
        let full_path = proj.root.join(relative_path);
        // The editor would be told to open a file that is not there, and
        // the window would say it opened it.
        if !full_path.is_file() {
            sound::play(Moment::Error);
            proj.notice_message = Some(if self.folder_gone {
                format!(
                    "couldn't open {relative_path}, because the project's folder was moved or deleted"
                )
            } else {
                format!("couldn't open {relative_path}, because it isn't there anymore")
            });
            cx.notify();
            return;
        }
        let pref = cx.global::<ThemeStore>().settings.editor;
        match platform::open_in_editor(&full_path, Some(line.max(1)), pref) {
            Ok(cmd) => {
                sound::play(Moment::Press);
                proj.notice_message = Some(format!(
                    "opened {} at line {} in {}",
                    relative_path,
                    line.max(1),
                    cmd.editor_label
                ));
            }
            Err(err) => {
                sound::play(Moment::Error);
                proj.notice_message = Some(format!("couldn't open your editor. {err}"));
            }
        }
        cx.notify();
    }

    fn ensure_quiz_ready(&mut self) {
        let explained = self
            .project
            .as_ref()
            .and_then(|p| self.parts.picture(&p.root))
            .and_then(|pic| pic.features.as_ref().map(|f| f.said.explained.clone()));
        let Some(proj) = self.project.as_mut() else {
            return;
        };
        let was_initialized = proj.quiz.initialized;
        proj.quiz
            .ensure_started_with_explained(&proj.index, &proj.root, explained.as_ref());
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
        self.sync_stack_for_quiz();
    }

    /// Ensures the Stack overview scopes to the current quiz question's view/root
    /// instead of staying stuck inside an unrelated drilled folder (e.g. `crates/app-gpui/`).
    fn sync_stack_for_quiz(&mut self) {
        let Some(proj) = self.project.as_mut() else {
            return;
        };
        let Some(question) = proj
            .quiz
            .current_question()
            .filter(|_| !proj.quiz.finished)
            .cloned()
        else {
            return;
        };
        if !question.view.is_empty() && proj.index.view(&question.view).is_some() {
            proj.active_view_id = question.view.clone();
        }
        let mut refs: Vec<String> = Vec::new();
        if let Some(subject) = proj.quiz.subject_id.as_ref() {
            refs.push(subject.clone());
        }
        for choice in &question.choices {
            if let Some(file) = choice.file.as_ref() {
                refs.push(file.clone());
            } else {
                refs.push(choice.id.clone());
            }
        }

        let mut backed_out = false;
        while self.stack.opened_folder().is_some() {
            let scene = self.stack.scene_for(&proj.root, &proj.index);
            let all_visible = !refs.is_empty()
                && refs.iter().all(|id| {
                    proj.index.node_index(id).is_none()
                        || block_of(&scene, &proj.index, id).is_some()
                });
            if all_visible {
                break;
            }
            self.stack.close_folder();
            backed_out = true;
        }
        if backed_out {
            self.remember_stack_folders();
        }
    }

    fn refresh_changes(&mut self, since_override: Option<String>, cx: &mut Context<Self>) {
        let Some(proj) = self.project.as_mut() else {
            return;
        };
        if let Some(since) = since_override {
            if proj.changes.since != since {
                if let Some(run) = self.change_run.as_mut() {
                    run.stop();
                }
                self.change_run = None;
                self.change_run_hash = None;
                proj.changes.explanation = None;
                proj.changes.diff_hash = None;
            }
            proj.changes.since = since;
        }
        proj.changes.commit_picker_open = false;
        proj.changes.copied_notice = None;
        proj.changes.loading = true;
        self.cached_diff_proof = None;
        self.changes_list_cache.invalidate();
        cx.notify();
        self.load_changes(cx);
    }

    /// The project was read again by itself, after a save or an edit by
    /// the agent: the list of changes follows. On the Changes tab it is
    /// read again now, without "Refreshing..." and without closing what
    /// the person has open there. On another tab it is read when the
    /// person next goes to Changes.
    fn changes_follow(&mut self, cx: &mut Context<Self>) {
        let Some(proj) = self.project.as_mut() else {
            return;
        };
        if proj.active_tab == ActiveTab::Changes {
            self.load_changes(cx);
        } else if !proj.changes.loading {
            proj.changes.loaded = false;
        }
    }

    /// Reads the changes since the chosen commit off the main thread.
    /// When a newer reading was started meanwhile, this one is dropped.
    fn load_changes(&mut self, cx: &mut Context<Self>) {
        let Some(proj) = self.project.as_ref() else {
            return;
        };
        self.changes_gen = self.changes_gen.wrapping_add(1);
        let reading = self.changes_gen;
        let root = proj.root.clone();
        let since = proj.changes.since.clone();
        let index = Arc::clone(&proj.index);

        let task = cx.background_executor().spawn(async move {
            if !root.is_dir() {
                anyhow::bail!(crate::views::changes::FOLDER_GONE);
            }
            let commits = load_recent_commits(&root);
            let changes = und_core::impact::changes_since(&root, &since)?;
            let impact = index.impact(&since, &changes);
            let parts = und_core::impact::changed_parts(&impact, &index);
            let diff_hash = (!parts.is_empty()).then(|| und_core::explain::change_hash(&parts));
            let explanation = if !parts.is_empty() {
                Store::open(&Store::default_path(&root))
                    .ok()
                    .and_then(|store| {
                        und_core::explain::change_explanation_of(&store, &parts)
                            .ok()
                            .flatten()
                    })
            } else {
                None
            };
            Ok::<_, anyhow::Error>((impact, commits, diff_hash, explanation))
        });

        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |view, cx| {
                if view.changes_gen != reading {
                    return;
                }
                view.cached_diff_proof = None;
                view.changes_list_cache.invalidate();
                if let Some(proj) = view.project.as_mut() {
                    match result {
                        Ok((impact, commits, diff_hash, explanation)) => {
                            proj.changes.apply_impact(impact, commits);
                            proj.changes.diff_hash = diff_hash.clone();
                            proj.changes.explanation = explanation;
                            let stale = view.change_run_hash != diff_hash
                                || diff_hash.is_none()
                                || proj.changes.explanation.is_some();
                            if stale {
                                if let Some(run) = view.change_run.as_mut() {
                                    run.stop();
                                }
                                view.change_run = None;
                                view.change_run_hash = None;
                            }
                        }
                        Err(err) => {
                            proj.changes.apply_error(err.to_string());
                            if let Some(run) = view.change_run.as_mut() {
                                run.stop();
                            }
                            view.change_run = None;
                            view.change_run_hash = None;
                        }
                    }
                }
                view.log_after_save("the list of changes was read again");
                cx.notify();
            });
        })
        .detach();
    }

    fn select_tab(&mut self, tab: ActiveTab, cx: &mut Context<Self>) {
        self.agent_screen = None;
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
            sound::play(Moment::View);
            self.prev_tab = old_tab;
            self.tab_change_gen = self.tab_change_gen.wrapping_add(1);
            if tab == ActiveTab::Story {
                self.story_enter_gen = self.story_enter_gen.wrapping_add(1);
            }
        }
        // The question of the first screen is not asked again after a
        // switch of tabs.
        if tab != ActiveTab::Map {
            self.ways_in = None;
            self.make_yours = None;
            self.parts_code_sheet = false;
        }
        if let Some(proj) = self.project.as_mut() {
            proj.set_tab(tab);
        }
        if needs_quiz_init {
            self.ensure_quiz_ready();
        } else if tab == ActiveTab::Quiz {
            self.sync_stack_for_quiz();
        }
        if needs_changes_load {
            self.refresh_changes(None, cx);
        }
        cx.notify();
    }

    /// Starts walking the current Changes tab diff on the Map tab.
    pub(super) fn walk_current_change(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(proj) = self.project.as_ref() else {
            return false;
        };
        if !self.parts.shows(&proj.root) {
            return false;
        }
        let Some(impact) = proj.changes.impact.as_ref() else {
            return false;
        };
        let parts = und_core::impact::changed_parts(impact, &proj.index);
        if parts.is_empty() {
            return false;
        }
        let said: &[Option<String>] = proj
            .changes
            .explanation
            .as_ref()
            .map(|explained| explained.parts.as_slice())
            .unwrap_or(&[]);
        if !self.parts.start_change_walk(&proj.index, &parts, said) {
            return false;
        }
        self.ways_in = None;
        self.select_tab(ActiveTab::Map, cx);
        true
    }

    fn step_territory_camera(
        &mut self,
        target: CameraState,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> CameraState {
        let snap = std::mem::take(&mut self.snap_territory_camera);
        if snap || self.drag_last_pos.is_some() || platform::reduce_motion_enabled() {
            self.visual_camera = target;
            self.last_target_camera = target;
            self.camera_tween = None;
            return target;
        }
        let now = crate::clock::now();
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
                crate::anim::request_next_frame(window, cx, "territory_camera_tween");
            } else {
                self.camera_tween = None;
            }
        }
        self.visual_camera
    }

    fn handle_root_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let modifiers = &event.keystroke.modifiers;
        if (modifiers.platform || modifiers.control)
            && !modifiers.alt
            && event.keystroke.key.eq_ignore_ascii_case("v")
            && self.try_paste_screenshot(cx)
        {
            return;
        }
        if modifiers.platform || modifiers.control || modifiers.alt {
            return;
        }
        // The settings panel covers what is behind it: no key goes there,
        // not even into a typed line; the panel's own keys do
        // (`press_key`). Esc closes the panel (`CloseOverlay`).
        if self.themes_open {
            self.press_key(event.keystroke.key.as_str(), modifiers.shift, window, cx);
            return;
        }
        // The Projects popover covers what is behind it too: Esc closes it
        // (`CloseOverlay`), while other keys do not act on the map behind it.
        if self.projects_open {
            return;
        }
        if self.agent_typing(event, cx) {
            return;
        }
        let search_open = self.project.as_ref().is_some_and(|proj| proj.search_open);
        if self.agent_screen.is_none() && !search_open && self.make_yours_typing(event, cx) {
            return;
        }
        // The agent, "make it yours", and Find screens cover the window too:
        // way 3's line and a feature's typed name behind them get no key; the
        // screens' own keys do (`press_key`).
        if self.agent_screen.is_none()
            && self.make_yours.is_none()
            && !search_open
            && (self.ways_in_typing(event, cx) || self.parts_typing(event, cx))
        {
            return;
        }
        self.press_key(event.keystroke.key.as_str(), modifiers.shift, window, cx);
    }

    /// A key without Cmd, Ctrl or Alt. `back` is `true` with Shift.
    fn press_key(&mut self, key: &str, back: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.themes_open {
            // The keys move among the choices of the panel and pick one.
            if !self.themes_closing {
                if let Some(panel_key) = PanelKey::from_key(key, back) {
                    self.themes_popover
                        .update(cx, |panel, cx| panel.key(panel_key, window, cx));
                }
            }
            return;
        }
        if self.agent_key(key, cx) {
            return;
        }
        if self.make_yours_key(key, back, cx) {
            return;
        }
        let Some(proj) = self.project.as_ref() else {
            self.handle_welcome_key(key, cx);
            return;
        };
        if proj.search_open || self.ask_bar.open {
            return;
        }
        let tab = proj.active_tab;
        let glides = !platform::reduce_motion_enabled();
        if tab == ActiveTab::Map && self.ways_in_key(key, cx) {
            return;
        }
        if tab == ActiveTab::Map && self.parts_key(key, back, cx) {
            return;
        }
        if tab == ActiveTab::Map && self.building_explain_key(key, cx) {
            return;
        }

        // Keys of every tab.
        match key {
            "/" => {
                self.open_search(window, cx);
                return;
            }
            "?" if matches!(tab, ActiveTab::Map | ActiveTab::Story) => {
                self.open_ask_bar(None, window, cx);
                return;
            }
            // A quarter turn: to the next of the four corner views.
            "r" => {
                if self.shows_parts() && !(tab == ActiveTab::Map && self.map_flat) {
                    self.parts.turn_by(if back { -90.0 } else { 90.0 }, glides);
                } else {
                    self.stack.turn_by(if back { -90.0 } else { 90.0 }, glides);
                }
                sound::play(Moment::View);
                cx.notify();
                return;
            }
            _ => {}
        }
        match tab {
            ActiveTab::Map => self.handle_map_key(key, back, cx),
            ActiveTab::Story => self.handle_story_key(key, cx),
            ActiveTab::Quiz => self.handle_quiz_key(key, cx),
            ActiveTab::Changes => self.handle_changes_key(key, cx),
        }
    }

    /// Escape, when no window is open over the tab: one level back. On
    /// the Map that is out of the list keys, then out of the selected
    /// file, then out of the opened folder. On Changes it is back to the
    /// list of all changes.
    fn go_back_one_level(&mut self, cx: &mut Context<Self>) {
        if self.stop_scan(cx) {
            return;
        }
        // First away: the sentence that another project could not be read.
        let error_shows =
            self.project.is_some() && self.agent_screen.is_none() && self.make_yours.is_none();
        if error_shows && self.error_message.take().is_some() {
            self.broken_map = None;
            sound::play(Moment::View);
            cx.notify();
            return;
        }
        // The open project's folder is gone: nothing in it can be used,
        // so one step back is back to the projects.
        if error_shows && self.folder_gone {
            sound::play(Moment::View);
            self.return_to_welcome(cx);
            return;
        }
        if self.agent_escape(cx) || self.make_yours_escape(cx) || self.ways_in_escape(cx) {
            return;
        }
        // If a docked code sheet was opened over the parts picture (via Find,
        // Story, Quiz, or Changes), Esc closes that sheet first so one press
        // returns cleanly to the 3D map.
        let on_map = self
            .project
            .as_ref()
            .is_some_and(|proj| proj.active_tab == ActiveTab::Map);
        if on_map && self.shows_parts() && self.parts_code_sheet {
            if let Some(proj) = self.project.as_mut() {
                proj.clear_selection();
            }
            self.parts.selected = None;
            self.cached_proof = None;
            self.expanded_neighbors = None;
            self.parts_code_sheet = false;
            sound::play(Moment::View);
            cx.notify();
            return;
        }
        if self.parts_escape(cx) {
            return;
        }
        if self.building_explain_escape(cx) {
            return;
        }
        if self.foreign_fresh_asked {
            self.foreign_fresh_asked = false;
            sound::play(Moment::View);
            cx.notify();
            return;
        }
        // The picture had nothing left to leave: the building waits behind
        // it and keeps its selection and folders.
        if on_map && self.shows_parts() {
            return;
        }
        let Some(proj) = self.project.as_mut() else {
            return;
        };
        match proj.active_tab {
            ActiveTab::Map if self.catch_up.is_some() => {
                self.leave_catch_up(cx);
                return;
            }
            ActiveTab::Map if self.list_keys || self.stack.cursor.is_some() => {
                self.list_keys = false;
                self.stack.cursor = None;
            }
            ActiveTab::Map if proj.selected_file_id.is_some() => {
                proj.clear_selection();
                self.cached_proof = None;
                self.expanded_neighbors = None;
            }
            ActiveTab::Map => {
                self.stack.close_folder();
                proj.set_stack_folders(self.stack.opened_folders());
            }
            ActiveTab::Changes if proj.changes.commit_picker_open => {
                proj.changes.commit_picker_open = false;
            }
            ActiveTab::Changes => {
                proj.changes.selected_file = None;
                proj.changes.copied_notice = None;
            }
            ActiveTab::Story | ActiveTab::Quiz => return,
        }
        sound::play(Moment::View);
        cx.notify();
    }

    /// Map: the arrow keys go from block to block, Enter opens, O gives
    /// the arrow keys to the outline list, F lays the building flat, P
    /// pins the block as a starting point, and Tab follows a beam.
    fn handle_map_key(&mut self, key: &str, back: bool, cx: &mut Context<Self>) {
        if self.catch_up.is_some() {
            self.handle_catch_up_key(key, cx);
            return;
        }
        // C starts the catch-up while one is offered.
        if key == "c" && self.catch_up_offer.is_some() {
            self.start_catch_up(cx);
            return;
        }
        let Some(proj) = self.project.as_mut() else {
            return;
        };
        let scene = self.stack.scene_for(&proj.root, &proj.index);
        let selected = proj
            .selected_file_id
            .as_deref()
            .and_then(|id| block_of(&scene, &proj.index, id));
        match key {
            "f" => {
                self.map_flat = !self.map_flat;
                sound::play(Moment::View);
                cx.notify();
            }
            // Pins the block the keys are at, or the selected file.
            "p" => {
                let at = self.stack.cursor.clone().or(proj.selected_file_id.clone());
                if let Some(id) = at {
                    self.toggle_pin(&id, cx);
                }
            }
            "o" => {
                sound::play(Moment::View);
                self.list_keys = !self.list_keys;
                if self.list_keys {
                    // The list is the panel while no file is selected.
                    let start = selected.or_else(|| scene.step_from(None, StackStep::After));
                    proj.clear_selection();
                    self.cached_proof = None;
                    self.expanded_neighbors = None;
                    self.move_cursor(start, &scene);
                } else {
                    self.stack.cursor = None;
                }
                cx.notify();
            }
            "left" | "right" | "up" | "down" if self.list_keys => {
                let order: Vec<&str> = scene
                    .outline()
                    .map(|(_, block)| block.id.as_str())
                    .collect();
                let at = self
                    .stack
                    .cursor
                    .as_deref()
                    .and_then(|cursor| order.iter().position(|id| *id == cursor));
                let to = match (at, key) {
                    (None, _) => 0,
                    (Some(at), "left" | "up") => at.saturating_sub(1),
                    (Some(at), _) => (at + 1).min(order.len().saturating_sub(1)),
                };
                let to = order.get(to).map(|id| id.to_string());
                sound::play(
                    if to.is_some() && to.as_deref() != self.stack.cursor.as_deref() {
                        Moment::Select
                    } else {
                        Moment::Cannot
                    },
                );
                self.move_cursor(to, &scene);
                cx.notify();
            }
            "left" | "right" | "up" | "down" => {
                let step = match key {
                    "left" => StackStep::Before,
                    "right" => StackStep::After,
                    "up" => StackStep::Up,
                    _ => StackStep::Down,
                };
                // A file block is selected at once. A folder block cannot
                // be selected, so there the keys move a cursor.
                if scene.grouped {
                    let to = scene.step_from(self.stack.cursor.as_deref(), step);
                    sound::play(if to.is_some() && to != self.stack.cursor {
                        Moment::Select
                    } else {
                        Moment::Cannot
                    });
                    self.stack.cursor = to;
                    cx.notify();
                } else if let Some(to) = scene.step_from(selected.as_deref(), step) {
                    self.select_on_map(&to, cx);
                } else {
                    sound::play(Moment::Cannot);
                }
            }
            "enter" => {
                if let Some(cursor) = self.stack.cursor.clone() {
                    self.pick_block(cursor, cx);
                } else if let Some(path) = selected {
                    self.open_project_file(&path, 1, cx);
                }
            }
            // Along a blue beam to a file this one uses. With Shift:
            // along a gold beam to a file that uses this one.
            "tab" => {
                let marks = map_marks(proj, &scene);
                let next = if back { marks.used_by } else { marks.uses };
                if let Some(to) = next.into_iter().next().filter(|_| !scene.grouped) {
                    self.select_on_map(&to, cx);
                } else {
                    sound::play(Moment::Cannot);
                }
            }
            _ => {}
        }
    }

    /// Puts the keyboard cursor on a block and brings its row into view.
    fn move_cursor(&mut self, to: Option<String>, scene: &Rc<StackScene>) {
        self.outline_cache.ensure(scene);
        if let Some(child) = to
            .as_deref()
            .and_then(|id| self.outline_cache.child_index(id))
        {
            self.outline_cache.reveal_item(child);
        }
        self.stack.cursor = to;
    }

    /// A click on a block or on its row in the outline list, and Enter on
    /// it: a folder opens, a file is selected.
    fn pick_block(&mut self, id: String, cx: &mut Context<Self>) {
        self.list_keys = false;
        match self.stack.pick(id) {
            StackClick::Block(id) => self.select_on_map(&id, cx),
            _ => {
                // Into a folder: another building.
                sound::play(Moment::View);
                self.remember_stack_folders();
                cx.notify();
            }
        }
    }

    /// Saves which folders are open on the Stack, so that the project
    /// opens in the same folder next time. Called after a folder was
    /// opened or closed.
    fn remember_stack_folders(&mut self) {
        if let Some(proj) = self.project.as_mut() {
            proj.set_stack_folders(self.stack.opened_folders());
        }
    }

    /// Pins a block as a starting point for the agent, or takes its pin
    /// away. `id` is a file or a folder block.
    fn toggle_pin(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(proj) = self.project.as_mut() else {
            return;
        };
        if proj.cached_map {
            sound::play(Moment::Cannot);
            proj.notice_message = Some(und_core::trust::PINS_OFF_READ_ONLY.to_string());
            cx.notify();
            return;
        }
        let mut next = self.pins.clone();
        let pinned = if next.remove(id) { false } else { next.add(id) };
        let saved = next.save(&proj.root);
        if saved.is_ok() {
            self.pins = next;
        }
        sound::play(if saved.is_ok() {
            Moment::Press
        } else {
            Moment::Error
        });
        proj.notice_message = Some(match saved {
            Ok(()) if pinned => PIN_NOTICE.to_string(),
            Ok(()) => "unpinned. your agent no longer sees this file first".to_string(),
            Err(err) if err.is::<und_core::trust::PinsOffReadOnly>() => {
                und_core::trust::PINS_OFF_READ_ONLY.to_string()
            }
            Err(err) => format!("couldn't save the pin. {err}"),
        });
        cx.notify();
    }

    /// Selects a file on the Map: its panel opens and its beams show.
    fn select_on_map(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(proj) = self.project.as_mut() else {
            return;
        };
        let before = proj.selected_file_id.clone();
        proj.select_file(id);
        proj.notice_message = None;
        if proj.selected_file_id != before {
            sound::play(Moment::Select);
            self.sheet_anim_gen = self.sheet_anim_gen.wrapping_add(1);
        }
        self.list_keys = false;
        self.stack.cursor = None;
        self.parts_code_sheet = self.shows_parts();
        if self.shows_parts() {
            self.parts.select_file(id);
        }
        self.refresh_cached_proof();
        cx.notify();
    }

    /// Story: the left and right arrows step through the stops. Enter on
    /// the last stop goes on to the quiz.
    fn handle_story_key(&mut self, key: &str, cx: &mut Context<Self>) {
        let Some(story) = self.story_state.clone() else {
            return;
        };
        let at_end = {
            let state = story.read(cx);
            state.step_number() >= state.total_steps()
        };
        match key {
            "right" | "space" => story.update(cx, |state, cx| {
                state.next_step();
                cx.notify();
            }),
            "left" => story.update(cx, |state, cx| {
                state.prev_step();
                cx.notify();
            }),
            "enter" if !at_end => sound::play(Moment::Cannot),
            "enter" if at_end => self.select_tab(ActiveTab::Quiz, cx),
            _ => {}
        }
    }

    /// Quiz: A to D (or 1 to 4) answer, Enter goes to the next question.
    /// After a wrong first answer, Enter is "Try again".
    /// On the result at the end, Enter plays again.
    fn handle_quiz_key(&mut self, key: &str, cx: &mut Context<Self>) {
        let Some(proj) = self.project.as_mut() else {
            return;
        };
        if proj.quiz.finished {
            if key == "enter" {
                sound::play(Moment::Press);
                proj.quiz.restart_fresh(&proj.index, &proj.root);
                self.sync_stack_for_quiz();
                cx.notify();
            }
            return;
        }
        if proj.quiz.is_current_answered() {
            if matches!(key, "enter" | "space") {
                proj.quiz.next_question(&proj.index);
                self.sync_stack_for_quiz();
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
            if proj.quiz.pick_choice(&proj.index, choice_idx) {
                cx.notify();
            }
        } else if key == "enter" && proj.quiz.try_again() {
            // After a wrong first pick, Enter is the main button too.
            cx.notify();
        }
    }

    /// Changes: the up and down arrows open the changed files one after
    /// the other. Escape goes back to the list.
    fn handle_changes_key(&mut self, key: &str, cx: &mut Context<Self>) {
        let Some(proj) = self.project.as_mut() else {
            return;
        };
        let Some(impact) = proj.changes.impact.as_ref() else {
            return;
        };
        let at = proj
            .changes
            .selected_file
            .as_deref()
            .and_then(|path| impact.changed.iter().position(|file| file.path == path));
        let to = match (key, at) {
            ("down", None) => 0,
            ("down", Some(at)) => (at + 1).min(impact.changed.len().saturating_sub(1)),
            ("up", Some(at)) => at.saturating_sub(1),
            _ => return,
        };
        if let Some(file) = impact.changed.get(to) {
            if at != Some(to) {
                sound::play(Moment::Select);
                self.sheet_anim_gen = self.sheet_anim_gen.wrapping_add(1);
            } else {
                sound::play(Moment::Cannot);
            }
            proj.changes.selected_file = Some(file.path.clone());
            proj.changes.copied_notice = None;
            cx.notify();
        }
    }

    /// Builds the picture of a building for the Welcome screen, off the main
    /// thread: the last opened project's saved map if it has one, else a
    /// small made-up building.
    fn load_welcome_stack(&mut self, cx: &mut Context<Self>) {
        let last_root = cx
            .global::<ThemeStore>()
            .settings
            .recent_projects
            .first()
            .map(|p| p.path.clone());
        if self.welcome_stack.scene.is_some() && self.welcome_stack.built_for == last_root {
            return;
        }
        let root_for_task = last_root.clone();
        let task = cx.background_executor().spawn(async move {
            let from_project = root_for_task.and_then(|root| {
                let store = Store::open_existing_for_project(&root).ok()??;
                let graph = store.load_graph().ok()?;
                let index = GraphIndex::new(graph);
                let scene = build_stack(&index, None, WELCOME_STACK_MAX_BLOCKS);
                (scene.block_count() >= 4).then_some(scene)
            });
            from_project.unwrap_or_else(|| stress_scene(WELCOME_SAMPLE_FACES))
        });
        cx.spawn(async move |this, cx| {
            let scene = task.await;
            let _ = this.update(cx, |view, cx| {
                // A newer load may have started for another project; keep
                // only the scene of the project that is first in the list now.
                let current = cx
                    .global::<ThemeStore>()
                    .settings
                    .recent_projects
                    .first()
                    .map(|p| p.path.clone());
                if current != last_root {
                    return;
                }
                view.welcome_stack.scene = Some(Rc::new(scene));
                view.welcome_stack.built_for = last_root;
                view.welcome_stack.shown_gen = view.welcome_stack.shown_gen.wrapping_add(1);
                cx.notify();
            });
        })
        .detach();
    }

    /// Up, Down and Enter on the Welcome screen move through the recent
    /// projects and open one. Returns `true` when the key was used.
    fn handle_welcome_key(&mut self, key: &str, cx: &mut Context<Self>) -> bool {
        if self.scanning.is_some() {
            return false;
        }
        let recent: Vec<PathBuf> = cx
            .global::<ThemeStore>()
            .settings
            .recent_projects
            .iter()
            .take(WELCOME_RECENT_ROWS)
            .map(|p| p.path.clone())
            .collect();
        if recent.is_empty() {
            return false;
        }
        let last = recent.len() - 1;
        let before = self.welcome_selected;
        match key {
            "down" => {
                self.welcome_selected =
                    Some(self.welcome_selected.map_or(0, |i| (i + 1).min(last)));
            }
            "up" => {
                self.welcome_selected =
                    Some(self.welcome_selected.map_or(last, |i| i.saturating_sub(1)));
            }
            "enter" => {
                let Some(path) = self.welcome_selected.and_then(|i| recent.get(i).cloned()) else {
                    return false;
                };
                sound::play(Moment::Press);
                self.start_scan(path, cx);
            }
            _ => return false,
        }
        if key != "enter" {
            sound::play(if self.welcome_selected != before {
                Moment::Select
            } else {
                Moment::Cannot
            });
        }
        cx.notify();
        true
    }

    /// While another project is read over the open one, or could not be
    /// read: the same words, bar and sentence as on the Welcome screen,
    /// in a strip above the open project, which stays as it is. And when
    /// the open project's folder is gone: a sentence that says so, and
    /// the way back to the projects.
    fn render_scan_over_project(
        &self,
        theme: &ThemeTokens,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if self.scanning.is_none() && self.error_message.is_none() && !self.folder_gone {
            return None;
        }
        let strip = div()
            .w_full()
            .flex_shrink_0()
            .px(px(20.0))
            // Room above glass buttons so their hover key hint ("Esc") never clips.
            .pt(px(26.0))
            .pb(px(12.0))
            .flex()
            .flex_col()
            .gap(px(8.0))
            .border_b_1()
            .border_color(rgba(theme.border_subtle));
        let strip = match (&self.scanning, &self.error_message) {
            (Some(scan), _) => {
                // The reading can be stopped by a click as well as by Esc;
                // the open project stays.
                let stop = glass_button(
                    "stop-reading-over-project-btn",
                    "Stop",
                    "Esc",
                    true,
                    theme,
                    window,
                    cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.stop_scan(cx);
                    }),
                );
                strip
                    .debug_selector(|| "scan-over-project".to_string())
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(14.0))
                            .child(
                                div()
                                    .font_family(FONT_UI_FAMILY)
                                    .text_size(px(13.0))
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(rgb(theme.text_primary))
                                    .child(format!("opening {}", scan.folder_name)),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .font_family(FONT_UI_FAMILY)
                                    .text_size(px(13.0))
                                    .text_color(rgb(theme.text_muted))
                                    .child(scan.stage_label.clone()),
                            )
                            .child(stop),
                    )
                    .child(scan_progress_bar(theme, scan.fraction))
            }
            (None, Some(message)) => {
                let dismiss = glass_button(
                    "dismiss-scan-error-btn",
                    "Dismiss",
                    "Esc",
                    false,
                    theme,
                    window,
                    cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.error_message = None;
                        this.broken_map = None;
                        sound::play(Moment::View);
                        cx.notify();
                    }),
                );
                strip
                    .debug_selector(|| "scan-error-over-project".to_string())
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(14.0))
                            .child(scan_error_line(theme, message).flex_1().min_w_0())
                            .child(dismiss),
                    )
                    .children(
                        self.broken_map
                            .as_ref()
                            .map(|_| make_new_map_row(theme, cx)),
                    )
            }
            (None, None) => {
                let name = self.project.as_ref()?.name.clone();
                let back = glass_button(
                    "folder-gone-back-btn",
                    FOLDER_GONE_BACK,
                    "Esc",
                    true,
                    theme,
                    window,
                    cx.listener(|this, _: &ClickEvent, _, cx| {
                        sound::play(Moment::Press);
                        this.return_to_welcome(cx);
                    }),
                );
                strip.debug_selector(|| "folder-gone-over-project".to_string()).child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(14.0))
                        .child(
                            scan_error_line(
                                theme,
                                &format!(
                                    "the folder of {name} was moved or deleted, so its files can't be read anymore"
                                ),
                            )
                            .flex_1()
                            .min_w_0(),
                        )
                        .child(back),
                )
            }
        };
        Some(strip.into_any_element())
    }

    /// `true` when the building-only foreign map strip should show above the
    /// workspace.
    fn shows_foreign_map_banner(&self) -> bool {
        self.ways_in.is_none()
            && self.catch_up.is_none()
            && !self.shows_parts()
            && self.project.as_ref().is_some_and(|proj| proj.foreign)
    }

    /// Above a building-only project whose `.und/graph.db` was made by someone
    /// else or for another folder (`!shows_parts && proj.foreign`): one plain
    /// sentence explaining why their words are left out, plus a two-step
    /// "Start fresh" / "Yes, start fresh" / "Keep map" control.
    fn render_foreign_map_banner(
        &self,
        theme: &ThemeTokens,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.shows_foreign_map_banner() {
            return None;
        }
        let proj = self.project.as_ref()?;
        let sentence = foreign_map_sentence(proj.from_folder.as_deref());
        let actions = if self.foreign_fresh_asked {
            let confirm = glass_button(
                "foreign-confirm-fresh-btn",
                "Yes, start fresh",
                "",
                true,
                theme,
                window,
                cx.listener(|this, _: &ClickEvent, _, cx| {
                    if std::mem::take(&mut this.foreign_fresh_asked) {
                        if let Some(root) = this.project.as_ref().map(|proj| proj.root.clone()) {
                            sound::play(Moment::Press);
                            this.start_fresh_map(&root, cx);
                        }
                    }
                }),
            );
            let keep = glass_button(
                "foreign-keep-map-btn",
                "Keep map",
                "Esc",
                false,
                theme,
                window,
                cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.foreign_fresh_asked = false;
                    sound::play(Moment::View);
                    cx.notify();
                }),
            );
            div()
                .flex()
                .flex_shrink_0()
                .items_center()
                .gap(px(8.0))
                .child(confirm)
                .child(keep)
        } else {
            let start_fresh = glass_button(
                "foreign-start-fresh-btn",
                foreign_start_fresh_label(proj.from_folder.as_deref()),
                "",
                true,
                theme,
                window,
                cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.foreign_fresh_asked = true;
                    sound::play(Moment::Press);
                    cx.notify();
                }),
            );
            div()
                .flex()
                .flex_shrink_0()
                .items_center()
                .child(start_fresh)
        };

        Some(
            div()
                .w_full()
                .flex_shrink_0()
                .px(px(20.0))
                .py(px(10.0))
                .flex()
                .items_center()
                .gap(px(14.0))
                .border_b_1()
                .border_color(rgba(theme.border_subtle))
                .debug_selector(|| "foreign-map-banner".to_string())
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .font_family(FONT_UI_FAMILY)
                        .text_size(px(13.0))
                        .text_color(rgb(theme.accent_warning))
                        .child(sentence),
                )
                .child(actions)
                .into_any_element(),
        )
    }

    /// `true` when the one-time private-cache notice strip should show above
    /// the workspace.
    fn shows_cache_notice_banner(&self) -> bool {
        self.catch_up.is_none()
            && self
                .project
                .as_ref()
                .is_some_and(|proj| proj.cache_notice.is_some())
    }

    /// Clears the one-time private-cache notice for the open project.
    fn dismiss_cache_notice(&mut self, cx: &mut Context<Self>) {
        if let Some(proj) = self.project.as_mut() {
            if proj.cache_notice.take().is_some() {
                sound::play(Moment::View);
                cx.notify();
            }
        }
    }

    /// Compact, dismissible one-time notice shown above a read-only project
    /// whose map lives in und's private cache folder (`trust::CACHED_MAP_NOTICE`).
    fn render_cache_notice_banner(
        &self,
        theme: &ThemeTokens,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.shows_cache_notice_banner() {
            return None;
        }
        let message = self.project.as_ref()?.cache_notice.as_ref()?.clone();
        let dismiss = glass_button(
            "cache-notice-dismiss-btn",
            "Got it",
            "",
            true,
            theme,
            window,
            cx.listener(|this, _: &ClickEvent, _, cx| {
                this.dismiss_cache_notice(cx);
            }),
        );
        Some(
            div()
                .w_full()
                .flex_shrink_0()
                .px(px(20.0))
                .py(px(10.0))
                .flex()
                .items_center()
                .gap(px(14.0))
                .border_b_1()
                .border_color(rgba(theme.border_subtle))
                .debug_selector(|| "cache-notice-banner".to_string())
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .font_family(FONT_UI_FAMILY)
                        .text_size(px(13.0))
                        .text_color(rgb(theme.text_secondary))
                        .child(message),
                )
                .child(div().flex().flex_shrink_0().items_center().child(dismiss))
                .into_any_element(),
        )
    }

    fn render_welcome(
        &mut self,
        theme: &ThemeTokens,
        recent_projects: &[RecentProject],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let reduce_motion = platform::reduce_motion_enabled();
        let window_width = f32::from(window.viewport_size().width);
        let wide = window_width >= WELCOME_TWO_COLUMN_WIDTH;
        let enter_ms = |step: u64| if reduce_motion { 1 } else { 380 + step * 90 };
        let rise = move |el: gpui::Div, id: &str, step: u64| {
            el.with_animation(
                SharedString::from(format!("welcome-in-{id}")),
                ease_out_anim(enter_ms(step)),
                move |el, t| {
                    let t = if reduce_motion { 1.0 } else { t };
                    el.opacity(t).mt(px((1.0 - t) * 12.0))
                },
            )
        };

        // The und wordmark: "und" in JetBrains Mono plus a block cursor in
        // the theme's accent. An SVG draws in one color, so the cursor is a
        // div. Sizes come from the outlines in und-wordmark.svg at 48 px tall.
        let wordmark = div()
            .flex()
            .items_start()
            .gap(px(10.1))
            .child(
                svg()
                    .path(UND_WORDMARK)
                    .w(px(104.8))
                    .h(px(48.0))
                    .text_color(rgb(theme.text_primary)),
            )
            .child(
                div()
                    .w(px(28.2))
                    .h(px(47.2))
                    .rounded(px(1.0))
                    .bg(rgb(theme.accent_primary)),
            );

        let tagline = div()
            .font_family(FONT_UI_FAMILY)
            .text_size(px(19.0))
            .line_height(px(27.0))
            .text_color(rgb(theme.text_secondary))
            .child("an exact map of your codebase, read from the code itself");

        let shortcut = if cfg!(target_os = "macos") {
            "⌘O"
        } else {
            "Ctrl O"
        };
        let hint: SharedString = "or drop one here".into();
        let open_button = glass_button(
            "open-project-folder-btn",
            "Open a folder",
            shortcut,
            true,
            theme,
            window,
            cx.listener(|this, _: &ClickEvent, _, cx| {
                this.prompt_open_folder(cx);
            }),
        );

        // While a project is read: what is read, how far it is, and the
        // one thing that can be done, "Stop". Nothing else looks
        // pressable.
        let top_line = match &self.scanning {
            Some(scan) => {
                let stop_button = glass_button(
                    "stop-reading-btn",
                    "Stop",
                    "Esc",
                    true,
                    theme,
                    window,
                    cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.stop_scan(cx);
                    }),
                );
                div()
                    .flex()
                    .items_center()
                    .gap(px(14.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(3.0))
                            .child(
                                div()
                                    .truncate()
                                    .font_family(FONT_UI_FAMILY)
                                    .text_size(px(15.0))
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(rgb(theme.text_primary))
                                    .child(format!("opening {}", scan.folder_name)),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .font_family(FONT_UI_FAMILY)
                                    .text_size(px(13.0))
                                    .text_color(rgb(theme.text_secondary))
                                    .child(scan.stage_label.clone()),
                            ),
                    )
                    .child(stop_button)
            }
            None => div()
                .flex()
                .items_center()
                .gap(px(14.0))
                .child(open_button)
                .child(
                    div()
                        .font_family(FONT_UI_FAMILY)
                        .text_size(px(13.0))
                        .text_color(rgb(theme.text_muted))
                        .child(hint),
                ),
        };

        let open_row = div()
            .flex()
            .flex_col()
            .gap(px(14.0))
            .child(top_line)
            .children(
                self.scanning
                    .as_ref()
                    .map(|scan| scan_progress_bar(theme, scan.fraction)),
            )
            .children(
                self.error_message
                    .as_ref()
                    .map(|msg| scan_error_line(theme, msg)),
            )
            .children(
                self.broken_map
                    .as_ref()
                    .map(|_| make_new_map_row(theme, cx)),
            );

        let now = unix_now();
        let selected = self.welcome_selected;
        // While a project is read the other projects wait: their rows
        // step back and cannot be pressed.
        let reading = self.scanning.is_some();
        // In a very low window five rows of two lines would not fit under
        // the button, so there the rows keep one line.
        let room_for_summaries =
            f32::from(window.viewport_size().height) >= WELCOME_SUMMARY_MIN_HEIGHT;
        let rows: Vec<AnyElement> = recent_projects
            .iter()
            .take(WELCOME_RECENT_ROWS)
            .enumerate()
            .map(|(idx, proj)| {
                let path = proj.path.clone();
                let group = SharedString::from(format!("recent-row-{idx}"));
                let is_selected = selected == Some(idx);
                // A second line under the name, only for a project that
                // has a summary. Without one the row is as high as before.
                let summary = recent_summary_line(proj).filter(|_| room_for_summaries);
                let extra_height = if summary.is_some() { 20.0 } else { 0.0 };
                div()
                    .id(SharedString::from(format!("recent-project-{idx}")))
                    .debug_selector(move || format!("recent-project-{idx}"))
                    .group(group.clone())
                    .w_full()
                    .h(px(40.0 + extra_height))
                    .border_t_1()
                    .border_color(rgba(theme.border_subtle))
                    .flex()
                    .items_center()
                    .when(reading, |el| el.opacity(0.4))
                    .when(!reading, |el| {
                        el.cursor_pointer().on_click(cx.listener(
                            move |this, _: &ClickEvent, _, cx| {
                                this.start_scan(path.clone(), cx);
                            },
                        ))
                    })
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .h(px(32.0 + extra_height))
                            .px(px(10.0))
                            .ml(px(-10.0))
                            .mr(px(-10.0))
                            .rounded(px(8.0))
                            .flex()
                            .flex_col()
                            .justify_center()
                            .gap(px(3.0))
                            .when(is_selected && !reading, |el| {
                                el.bg(rgba(theme.control_hover_bg))
                            })
                            .when(!reading, |el| {
                                el.group_hover(group.clone(), |s| {
                                    s.bg(rgba(theme.control_hover_bg))
                                })
                            })
                            .child(
                                div()
                                    .w_full()
                                    .flex()
                                    .items_center()
                                    .gap(px(12.0))
                                    .child(
                                        div()
                                            .flex_shrink_0()
                                            .font_family(FONT_UI_FAMILY)
                                            .text_size(px(13.5))
                                            .font_weight(FontWeight::NORMAL)
                                            .text_color(rgb(theme.text_primary))
                                            .child(proj.name.clone()),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .truncate()
                                            .font_family(FONT_MONO_FAMILY)
                                            .text_size(px(11.5))
                                            .text_color(rgb(theme.text_muted))
                                            .when(!reading, |el| {
                                                el.group_hover(group.clone(), |s| {
                                                    s.text_color(rgb(theme.text_secondary))
                                                })
                                            })
                                            .child(abbreviate_path(&proj.path)),
                                    )
                                    .children({
                                        let (cue, ago_tail) = recent_row_meta(
                                            proj.explain_progress,
                                            proj.opened_at,
                                            now,
                                        );
                                        let cue_color = match proj.explain_progress {
                                            ExplainProgress::Paused => theme.accent_warning,
                                            ExplainProgress::Saved | ExplainProgress::None => {
                                                theme.text_secondary
                                            }
                                        };
                                        (cue.is_some() || ago_tail.is_some()).then(|| {
                                            div()
                                                .flex_shrink_0()
                                                .flex()
                                                .items_center()
                                                .font_family(FONT_UI_FAMILY)
                                                .text_size(px(12.0))
                                                .children(cue.map(|text| {
                                                    div().text_color(rgb(cue_color)).child(text)
                                                }))
                                                .children(ago_tail.map(|text| {
                                                    div()
                                                        .text_color(rgb(theme.text_muted))
                                                        .child(text)
                                                }))
                                        })
                                    }),
                            )
                            .children(summary.map(|line| {
                                // `truncate` cuts once more if the window
                                // is too narrow even for the cut line.
                                div()
                                    .w_full()
                                    .truncate()
                                    .font_family(FONT_UI_FAMILY)
                                    .text_size(px(12.5))
                                    .text_color(rgb(theme.text_secondary))
                                    .child(line)
                            })),
                    )
                    .into_any_element()
            })
            .collect();
        let recent_list = (!rows.is_empty())
            .then(|| div().w_full().pt(px(10.0)).flex().flex_col().children(rows));

        let left = div()
            .w_full()
            .max_w(px(440.0))
            .flex_shrink_0()
            .flex()
            .flex_col()
            .gap(px(28.0))
            .child(rise(div().child(wordmark), "wordmark", 0))
            .child(rise(div().child(tagline), "tagline", 1))
            .child(rise(div().child(open_row), "open", 2))
            .children(recent_list.map(|list| rise(list, "recent", 3)));

        let building = (wide)
            .then(|| self.welcome_stack.scene.clone())
            .flatten()
            .map(|scene| {
                let turn = if reduce_motion {
                    self.welcome_stack.turn
                } else {
                    self.welcome_stack.turn
                        + crate::clock::since(self.welcome_stack.started).as_secs_f32()
                            * WELCOME_SPIN_SPEED
                };
                let tilt = self.welcome_stack.tilt;
                if !reduce_motion && window.is_window_active() && !self.welcome_tick_pending {
                    // 30 pictures a second is smooth for a slow turn and
                    // costs half of drawing every frame.
                    self.welcome_tick_pending = true;
                    cx.spawn(async move |this, cx| {
                        cx.background_executor()
                            .timer(Duration::from_millis(33))
                            .await;
                        let _ = this.update(cx, |view, cx| {
                            view.welcome_tick_pending = false;
                            if view.project.is_none() {
                                cx.notify();
                            }
                        });
                    })
                    .detach();
                }
                let weak_start = cx.weak_entity();
                let weak_move = cx.weak_entity();
                let weak_end = cx.weak_entity();
                let canvas = render_stack_canvas(StackCanvasProps {
                    scene,
                    camera: StackCamera {
                        turn,
                        tilt,
                        ..StackCamera::default()
                    },
                    theme,
                    marks: StackMarks::default(),
                    folder: None,
                    frame: Rc::new(Cell::new(None)),
                    // The building of the Welcome screen is not zoomed.
                    painted_at: Rc::new(Cell::new(None)),
                    log: None,
                    actions: StackActions {
                        on_press: Rc::new(move |position, _window, cx| {
                            let _ = weak_start.update(cx, |this, _| {
                                this.welcome_stack.drag_from = Some(position);
                            });
                        }),
                        on_move: Rc::new(move |position, pressed, _window, cx| {
                            let _ = weak_move.update(cx, |this, cx| {
                                let stack = &mut this.welcome_stack;
                                if !pressed {
                                    stack.drag_from = None;
                                    return;
                                }
                                if let Some(from) = stack.drag_from.replace(position) {
                                    stack.turn += f32::from(position.x - from.x) * 0.4;
                                    stack.tilt = (stack.tilt
                                        + f32::from(position.y - from.y) * 0.25)
                                        .clamp(12.0, 60.0);
                                    cx.notify();
                                }
                            });
                        }),
                        on_release: Rc::new(move |_position, _window, cx| {
                            let _ = weak_end.update(cx, |this, _| {
                                this.welcome_stack.drag_from = None;
                            });
                        }),
                        // The Welcome building only turns.
                        on_scroll: Rc::new(|_, _, _, _, _| {}),
                        on_back: Rc::new(|_, _| {}),
                        on_look_back: Rc::new(|_, _| {}),
                        on_legend: Rc::new(|_, _| {}),
                    },
                    labels: false,
                    click_hint: "",
                    look_back: None,
                    legend_open: false,
                });
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .flex()
                    .cursor_grab()
                    .child(canvas)
                    .with_animation(
                        SharedString::from(format!(
                            "welcome-stack-in-{}",
                            self.welcome_stack.shown_gen
                        )),
                        ease_out_anim(if reduce_motion { 1 } else { 900 }),
                        move |el, t| el.opacity(if reduce_motion { 1.0 } else { t }),
                    )
            });

        div()
            .id("welcome-panel")
            .flex_1()
            .w_full()
            .min_h_0()
            .overflow_hidden()
            .rounded_t(px(14.0))
            .bg(rgb(theme.canvas_bg))
            .border_t_1()
            .border_color(rgba(theme.border_subtle))
            .flex()
            .items_center()
            .when(wide, |el| el.pl(px(88.0)).pr(px(24.0)).gap(px(24.0)))
            .when(!wide, |el| el.justify_center().px(px(32.0)))
            .child(left)
            .children(building)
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
        if self.catch_up.is_some() {
            return self.render_catch_up_workspace(theme, window, cx);
        }
        if let Some(screen) = self.ways_in_element(theme, window, cx) {
            return workspace(theme, screen, None);
        }
        // Keep the bottom canvas code tray synced with the layered Stage HUD's
        // `Show code` / `Hide code` toggle during staged feature walkthroughs.
        let staged_feature_walk = self.parts.follow.is_some()
            && self.parts.way().is_some_and(|w| {
                matches!(w.source, crate::canvas::parts_follow::WaySource::Feature(_))
                    && w.has_stages()
            });
        self.parts.hide_walk_tray = staged_feature_walk && !self.show_walk_code;
        self.sync_walk_stage_anim();
        let parts = self.parts_element(theme, window, cx);
        let shows_parts = parts.is_some();
        if !shows_parts {
            self.refresh_offer(cx);
        }
        let building_explain = !shows_parts && self.parts.explain.is_some();
        let explain_running = building_explain
            && self
                .parts
                .explain
                .as_ref()
                .is_some_and(|run| run.step == crate::canvas::parts_explain::Step::Running);
        if !shows_parts || self.parts_code_sheet {
            self.refresh_cached_proof();
        }
        let Some(proj) = &self.project else {
            return div().into_any_element();
        };

        let weak_switch = cx.weak_entity();
        let view_switch = ((!shows_parts || self.map_flat) && !building_explain).then(|| {
            render_view_switch(
                self.map_flat,
                theme,
                Rc::new(move |flat, _window, cx| {
                    let _ = weak_switch.update(cx, |this, cx| {
                        this.map_flat = flat;
                        cx.notify();
                    });
                }),
            )
        });
        let picture = if self.map_flat {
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
                        this.snap_territory_camera = false;
                        if let Some(proj) = this.project.as_mut() {
                            proj.camera.zoom_in();
                            cx.notify();
                        }
                    });
                }),
                on_zoom_out: Rc::new(move |_window, cx| {
                    let _ = weak_zo.update(cx, |this, cx| {
                        this.snap_territory_camera = false;
                        if let Some(proj) = this.project.as_mut() {
                            proj.camera.zoom_out();
                            cx.notify();
                        }
                    });
                }),
                on_fit_camera: Rc::new(move |_window, cx| {
                    let _ = weak_fit.update(cx, |this, cx| {
                        this.snap_territory_camera = false;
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

            div()
                .flex_1()
                .min_w_0()
                .h_full()
                .flex()
                .debug_selector(|| "canvas-mode-territory".to_string())
                .child(render_territory_canvas(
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
                        painted_at: self.stack.painted_at.clone(),
                    },
                    territory_callbacks,
                ))
                .into_any_element()
        } else if let Some(parts) = parts {
            parts
        } else {
            div()
                .flex_1()
                .min_w_0()
                .h_full()
                .bg(rgb(theme.canvas_bg))
                .into_any_element()
        };
        let building_overlay = if building_explain {
            self.building_explain_overlay(theme, window, cx)
        } else {
            Vec::new()
        };
        let picture = if explain_running {
            div()
                .flex()
                .flex_1()
                .min_w_0()
                .h_full()
                .opacity(0.45)
                .child(picture)
                .into_any_element()
        } else {
            picture
        };
        let weak_wheel_kind = cx.weak_entity();
        let territory_el = div()
            .relative()
            .flex()
            .flex_1()
            .min_w_0()
            .h_full()
            .when(self.map_flat, |el| {
                el.on_scroll_wheel(move |event: &ScrollWheelEvent, _window, cx| {
                    // Bypass the 220ms CameraTween only for continuous trackpad
                    // pixel scrolls; discrete mouse wheels (`Lines`) keep smooth easing.
                    let is_pixels = matches!(event.delta, ScrollDelta::Pixels(_));
                    let _ = weak_wheel_kind.update(cx, |this, _| {
                        this.snap_territory_camera = is_pixels;
                    });
                })
            })
            .child(picture)
            .children(view_switch)
            .children(building_overlay);

        let code_sheet_el = ((!shows_parts || self.parts_code_sheet) && !building_explain)
            .then_some(proj.selected_file_id.as_deref())
            .flatten()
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
                let weak_pin = cx.weak_entity();
                let pin_id = detail.node.id.clone();

                Some(render_code_sheet(
                    CodeSheetProps {
                        index: &proj.index,
                        active_view_id: &proj.active_view_id,
                        detail: &detail,
                        proof,
                        expanded_neighbors: self.expanded_neighbors,
                        show_full_file: self.show_full_file,
                        copied_notice: proj.notice_message.as_deref(),
                        pinned: self.pins.contains(&detail.node.id),
                        pins_disabled: proj.cached_map,
                        knows: self.understood.mark(&detail.node.id, &self.file_hashes),
                        theme,
                    },
                    CodeSheetActions {
                        on_toggle_pin: Rc::new(move |_window, cx| {
                            let _ = weak_pin.update(cx, |this, cx| this.toggle_pin(&pin_id, cx));
                        }),
                        on_close: Rc::new(move |_window, cx| {
                            let _ = weak_close.update(cx, |this, cx| {
                                if let Some(proj) = this.project.as_mut() {
                                    proj.clear_selection();
                                }
                                this.cached_proof = None;
                                this.expanded_neighbors = None;
                                this.parts_code_sheet = false;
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
                                    proj.notice_message = Some("copied".to_string());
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
                                sound::play(Moment::Press);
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
                .size_full()
                .overflow_hidden()
                .child(div().size_full().child(sheet).with_animation(
                    SharedString::from(format!("code-sheet-anim-{sheet_gen}")),
                    ease_out_anim(SHEET_TRANSITION_MS),
                    |el, t| el.opacity(0.2 + 0.8 * t).ml(px((1.0 - t) * 12.0)),
                ))
                .into_any_element()
        });

        let has_code_sheet = code_sheet_animated.is_some();
        let map_notice = (!has_code_sheet)
            .then(|| proj.notice_message.clone())
            .flatten()
            .map(|msg| {
                div()
                    .id("map-notice-banner")
                    .absolute()
                    .top(px(14.0))
                    .left(px(16.0))
                    .max_w(px(460.0))
                    .px(px(12.0))
                    .py(px(7.0))
                    .rounded_full()
                    .bg(rgb(theme.popover_bg))
                    .border_1()
                    .border_color(rgba(theme.border_strong))
                    .font_family(FONT_UI_FAMILY)
                    .text_size(px(12.0))
                    .text_color(rgb(theme.text_primary))
                    .child(msg)
            });
        let ask_overlay = (!has_code_sheet || self.ask_bar.open)
            .then(|| self.render_ask_overlay(theme, cx))
            .flatten();
        let walk_hud = (!has_code_sheet)
            .then(|| self.render_walk_stage_or_about_hud(theme, window, cx))
            .flatten();
        let top_right_hud = (ask_overlay.is_some() || walk_hud.is_some()).then(|| {
            div()
                .absolute()
                .top(px(14.0))
                .right(px(16.0))
                .flex()
                .flex_col()
                .items_end()
                .gap(px(8.0))
                .children(ask_overlay)
                .children(walk_hud)
        });
        let territory_el = territory_el.children(map_notice).children(top_right_hud);

        let panel = if shows_parts {
            if self.parts_code_sheet {
                code_sheet_animated
            } else {
                None
            }
        } else if building_explain {
            None
        } else {
            code_sheet_animated.or_else(|| {
                let scene = self.stack.scene_for(&proj.root, &proj.index);
                let known = catchup::known_blocks(&self.understood, &self.file_hashes, &scene);
                let pinned_blocks = pin_blocks(&self.pins, &scene);
                self.outline_cache.ensure(&scene);
                let weak_pick = cx.weak_entity();
                let (weak_start, weak_put_off) = (cx.weak_entity(), cx.weak_entity());
                let offer = self.catch_up_offer.as_ref().map(|offer| OutlineOffer {
                    changed_files: offer.changed_files,
                    questions: offer.questions.len(),
                    put_off: self.catch_up_put_off,
                    on_start: Rc::new(move |_window, cx| {
                        let _ = weak_start.update(cx, |this, cx| this.start_catch_up(cx));
                    }),
                    on_put_off: Rc::new(move |_window, cx| {
                        let _ = weak_put_off.update(cx, |this, cx| {
                            this.catch_up_put_off = true;
                            cx.notify();
                        });
                    }),
                });
                Some(render_outline_sheet(
                    OutlineSheetProps {
                        scene: &scene,
                        cursor: self.stack.cursor.as_deref().filter(|_| self.list_keys),
                        cache: &self.outline_cache,
                        agent: &self.agent.rows(agent::now_ms()),
                        pinned: &pinned_blocks,
                        known: &known,
                        offer,
                        theme,
                    },
                    Rc::new(move |id, _window, cx| {
                        let _ = weak_pick.update(cx, |this, cx| this.pick_block(id.clone(), cx));
                    }),
                ))
            })
        };
        workspace(theme, territory_el, panel)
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

    /// Builds the Quiz focus overlay (subject highlight + clickable A/B/C/D
    /// choice badges) on the active bespoke 3D scene.
    fn build_quiz_focus(&self, quiz: &QuizSessionSlot, proj: &ProjectState) -> QuizFocus {
        let Some(picture) = self.parts.picture(&proj.root) else {
            return QuizFocus {
                answered: true,
                ..QuizFocus::default()
            };
        };
        if quiz.finished {
            return QuizFocus {
                answered: true,
                ..QuizFocus::default()
            };
        }
        let Some(question) = quiz.current_question() else {
            return QuizFocus {
                answered: true,
                ..QuizFocus::default()
            };
        };
        let (scene, words) = self.parts.active_scene_and_words(&picture);
        let subject = quiz
            .subject_id
            .as_deref()
            .and_then(|id| focus_target_for_file(scene, words, &proj.index, id));
        let mut choices = Vec::with_capacity(question.choices.len());
        for (index, choice) in question.choices.iter().enumerate() {
            let target = choice
                .file
                .as_deref()
                .and_then(|file| focus_target_for_file(scene, words, &proj.index, file))
                .or_else(|| focus_target_for_file(scene, words, &proj.index, &choice.id))
                .or_else(|| (!scene.grounds.is_empty()).then_some(FocusTarget::Ground(0)));
            let Some(target) = target else {
                continue;
            };
            let matches_id = |wanted: Option<&str>| {
                wanted.is_some_and(|w| {
                    w == choice.id || choice.file.as_deref().is_some_and(|f| f == w)
                })
            };
            let visual = if matches_id(quiz.correct_id.as_deref()) {
                ChoiceVisual::Correct
            } else if matches_id(quiz.wrong_id.as_deref()) {
                ChoiceVisual::Wrong
            } else {
                ChoiceVisual::Neutral
            };
            let letter = char::from(b'A' + index.min(25) as u8);
            choices.push(QuizChoiceMark {
                index,
                letter,
                target,
                visual,
            });
        }
        QuizFocus {
            subject,
            choices,
            answered: quiz.answered_id.is_some() || quiz.finished,
        }
    }

    /// Builds the Changes focus overlay (edited, added, affected, selected) on
    /// the active bespoke 3D scene.
    fn build_changes_focus(&self, proj: &ProjectState) -> ChangesFocus {
        let (Some(picture), Some(impact)) =
            (self.parts.picture(&proj.root), proj.changes.impact.as_ref())
        else {
            return ChangesFocus::default();
        };
        let (scene, words) = self.parts.active_scene_and_words(&picture);
        let selected = proj.changes.selected_file.as_deref();
        let mut marks: Vec<ChangeMark> = Vec::new();
        for file in &impact.changed {
            let accent = match ChangeKind::of(file.status) {
                ChangeKind::New => ChangeAccent::Added,
                ChangeKind::Edited => ChangeAccent::Edited,
                ChangeKind::Deleted => continue,
            };
            let Some(target) = focus_target_for_file(scene, words, &proj.index, &file.path) else {
                continue;
            };
            marks.push(ChangeMark {
                path: file.path.clone(),
                accent,
                selected: selected == Some(file.path.as_str()),
                target,
            });
        }
        for file in &impact.affected {
            if und_core::lang::is_test_path(&file.path) || marks.iter().any(|m| m.path == file.path)
            {
                continue;
            }
            let Some(target) = focus_target_for_file(scene, words, &proj.index, &file.path) else {
                continue;
            };
            marks.push(ChangeMark {
                path: file.path.clone(),
                accent: ChangeAccent::Affected,
                selected: selected == Some(file.path.as_str()),
                target,
            });
        }
        ChangesFocus { marks }
    }

    /// The Map tab while the person is in a catch-up: the bespoke 3D picture
    /// highlights the file of the stop, or shows A/B/C/D badges for the question.
    fn render_catch_up_workspace(
        &mut self,
        theme: &ThemeTokens,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(proj) = self.project.as_ref() else {
            return div().into_any_element();
        };
        let Some(run) = self.catch_up.as_ref() else {
            return div().into_any_element();
        };
        let marks = self.understood.marks(&self.file_hashes);
        let (focus_key, focus) = match run.page() {
            catchup::Page::Stop(idx, stop) => {
                let target = self.parts.picture(&proj.root).and_then(|picture| {
                    let (scene, words) = self.parts.active_scene_and_words(&picture);
                    focus_target_for_file(scene, words, &proj.index, &stop.file)
                });
                (40_000 + idx as u64, CatchUpFocus::Stop { target })
            }
            catchup::Page::Question(idx) => (
                41_000 + idx as u64,
                CatchUpFocus::Question(self.build_quiz_focus(&run.quiz, proj)),
            ),
            catchup::Page::End => {
                let mut known_blocks = Vec::new();
                let mut known_slabs = Vec::new();
                let mut known_grounds = Vec::new();
                if let Some(picture) = self.parts.picture(&proj.root) {
                    let (scene, words) = self.parts.active_scene_and_words(&picture);
                    for (path, knows) in &marks {
                        if *knows == Knows::Now {
                            if let Some(target) =
                                focus_target_for_file(scene, words, &proj.index, path)
                            {
                                match target {
                                    FocusTarget::Block(b) if !known_blocks.contains(&b) => {
                                        known_blocks.push(b);
                                    }
                                    FocusTarget::Slab(s) if !known_slabs.contains(&s) => {
                                        known_slabs.push(s);
                                    }
                                    FocusTarget::Ground(g) if !known_grounds.contains(&g) => {
                                        known_grounds.push(g);
                                    }
                                    _ => {}
                                }
                            }
                        }
                    }
                }
                (
                    42_000,
                    CatchUpFocus::End {
                        known_blocks,
                        known_slabs,
                        known_grounds,
                    },
                )
            }
        };
        let picture = self
            .parts_focus_element(theme, focus_key, TabFocus::CatchUp(focus), window, cx)
            .unwrap_or_else(|| {
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .bg(rgb(theme.canvas_bg))
                    .into_any_element()
            });
        let (Some(proj), Some(run)) = (&self.project, &self.catch_up) else {
            return div().into_any_element();
        };
        let (weak_next, weak_back, weak_skip, weak_leave, weak_pick) = (
            cx.weak_entity(),
            cx.weak_entity(),
            cx.weak_entity(),
            cx.weak_entity(),
            cx.weak_entity(),
        );
        let sheet = render_catch_up_sheet(
            CatchUpSheetProps {
                index: &proj.index,
                run,
                marks: &marks,
                theme,
            },
            CatchUpSheetActions {
                on_next: Rc::new(move |_window, cx| {
                    let _ = weak_next.update(cx, |this, cx| this.handle_catch_up_key("right", cx));
                }),
                on_back: Rc::new(move |_window, cx| {
                    let _ = weak_back.update(cx, |this, cx| this.handle_catch_up_key("left", cx));
                }),
                on_skip: Rc::new(move |_window, cx| {
                    let _ = weak_skip.update(cx, |this, cx| {
                        let (Some(proj), Some(run)) =
                            (this.project.as_ref(), this.catch_up.as_mut())
                        else {
                            return;
                        };
                        if run.skip(&proj.index) {
                            this.catch_up_page_changed(cx);
                        }
                    });
                }),
                on_leave: Rc::new(move |_window, cx| {
                    let _ = weak_leave.update(cx, |this, cx| this.leave_catch_up(cx));
                }),
                on_pick_choice: Rc::new(move |choice, _window, cx| {
                    let _ = weak_pick.update(cx, |this, cx| this.answer_catch_up(choice, cx));
                }),
            },
        );
        workspace(theme, picture, Some(sheet))
    }

    /// A pinch on the trackpad. It zooms the picture under the pointer,
    /// as Cmd or Ctrl with scrolling does.
    fn pinched(&mut self, magnification: f32, window: &mut Window, cx: &mut Context<Self>) {
        let on_flat_map = self
            .project
            .as_ref()
            .is_some_and(|proj| proj.active_tab == ActiveTab::Map && self.map_flat);
        let on_parts = self.shows_parts() && !on_flat_map;
        let painted_at = if on_parts {
            &self.parts.painted_at
        } else {
            &self.stack.painted_at
        };
        let over_picture = painted_at
            .get()
            .is_some_and(|picture| picture.contains(&window.mouse_position()));
        let covered = self.themes_open
            || self.projects_open
            || self.project.as_ref().is_some_and(|proj| proj.search_open);
        let Some(step) = pinch_step(magnification, over_picture, covered) else {
            return;
        };
        let Some(proj) = self.project.as_mut() else {
            return;
        };
        if on_parts {
            self.parts.zoom_by(step, false);
        } else if proj.active_tab == ActiveTab::Map && self.map_flat {
            self.snap_territory_camera = true;
            proj.camera.zoom_by(step);
        } else {
            self.stack.zoom_by(step, false);
        }
        cx.notify();
    }

    /// The zoom keys. `by` is how much nearer the picture comes; `None`
    /// is "Fit". The Stack is the picture of every tab, but for the Map
    /// laid flat.
    fn zoom_picture(&mut self, by: Option<f32>, cx: &mut Context<Self>) {
        if self.zoom_parts(by, cx) {
            return;
        }
        let Some(proj) = self.project.as_mut() else {
            return;
        };
        let glides = !platform::reduce_motion_enabled();
        if proj.active_tab == ActiveTab::Map && self.map_flat {
            self.snap_territory_camera = false;
            match by {
                Some(by) if by > 0.0 => proj.camera.zoom_in(),
                Some(_) => proj.camera.zoom_out(),
                None => proj.camera.reset_fit(),
            }
        } else {
            match by {
                Some(by) => self.stack.zoom_by(by, glides),
                // On a tab that sends the camera to its files, "Fit"
                // goes back to them.
                None => self.stack.look_again(glides),
            }
        }
        cx.notify();
    }

    /// A click on the Stack. What it does depends on the tab: it selects
    /// a file on the Map, answers on the Quiz, and opens what changed in a
    /// file on Changes.
    fn stack_released(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        let click = self.stack.release(position);
        let Some(proj) = self.project.as_mut() else {
            return;
        };
        let in_catch_up = proj.active_tab == ActiveTab::Map && self.catch_up.is_some();
        match (proj.active_tab, click) {
            (_, StackClick::Drag) => {}
            (_, StackClick::Folder) => {
                proj.set_stack_folders(self.stack.opened_folders());
                cx.notify();
            }
            // In the catch-up a click answers the question that is asked,
            // and does nothing at a stop.
            (_, StackClick::Block(id)) if in_catch_up => {
                let scene = self.stack.scene_for(&proj.root, &proj.index);
                let choice = self.catch_up.as_ref().and_then(|run| {
                    quiz_choice_blocks(&run.quiz, &proj.index, &scene)
                        .into_iter()
                        .find(|(_, block)| *block == id)
                });
                if let Some((number, _)) = choice {
                    self.answer_catch_up(number, cx);
                }
            }
            (_, StackClick::Empty) if in_catch_up => {}
            (ActiveTab::Map, StackClick::Block(id)) => self.select_on_map(&id, cx),
            (ActiveTab::Map, StackClick::Empty) => {
                proj.clear_selection();
                self.cached_proof = None;
                self.expanded_neighbors = None;
                cx.notify();
            }
            (ActiveTab::Quiz, StackClick::Block(id)) => {
                let scene = self.stack.scene_for(&proj.root, &proj.index);
                let choice = quiz_choice_blocks(&proj.quiz, &proj.index, &scene)
                    .into_iter()
                    .find(|(_, block)| *block == id);
                if let Some((number, _)) = choice {
                    if proj.quiz.pick_choice(&proj.index, number) {
                        cx.notify();
                    }
                }
            }
            (ActiveTab::Changes, StackClick::Block(id)) => {
                let scene = self.stack.scene_for(&proj.root, &proj.index);
                let file = proj.changes.impact.as_ref().and_then(|impact| {
                    impact
                        .changed
                        .iter()
                        .filter(|file| ChangeKind::of(file.status) != ChangeKind::Deleted)
                        .find(|file| scene.block_id_of(&file.path).as_deref() == Some(&id))
                        .map(|file| file.path.clone())
                });
                if let Some(path) = file {
                    if proj.changes.selected_file.as_deref() != Some(path.as_str()) {
                        sound::play(Moment::Select);
                        self.sheet_anim_gen = self.sheet_anim_gen.wrapping_add(1);
                    }
                    proj.changes.selected_file = Some(path);
                    proj.changes.copied_notice = None;
                    cx.notify();
                }
            }
            _ => {}
        }
    }

    fn render_story_workspace(
        &mut self,
        theme: &ThemeTokens,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (Some(story), Some(sheet), Some(proj)) =
            (&self.story_state, &self.story_sheet, &self.project)
        else {
            return div().flex_1().into_any_element();
        };
        let story_snapshot = story.read(cx).clone();
        let stop = story_snapshot.current_stop().clone();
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
            let line = picked.line;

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
            let _ = line;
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

        let ask_overlay = self.render_ask_overlay(theme, cx);
        let top_right = div()
            .absolute()
            .top(px(14.0))
            .right(px(16.0))
            .flex()
            .flex_col()
            .items_end()
            .gap(px(8.0))
            .children(ask_overlay)
            .children(picked_card);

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
            .absolute()
            .bottom(px(16.0))
            .left_0()
            .right_0()
            .px(px(20.0))
            .flex()
            .justify_center()
            .child(sheet_el);

        // Full-canvas bespoke 3D scene — no 440px side panel!
        workspace(
            theme,
            div()
                .relative()
                .flex_1()
                .size_full()
                .overflow_hidden()
                .bg(rgb(theme.canvas_bg))
                .child(picture)
                .child(top_headline)
                .child(top_right)
                .child(bottom_bar)
                .into_any_element(),
            None,
        )
    }

    fn render_quiz_workspace(
        &mut self,
        theme: &ThemeTokens,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.ensure_quiz_ready();
        let Some(proj) = &self.project else {
            return div().into_any_element();
        };
        let focus = self.build_quiz_focus(&proj.quiz, proj);
        let focus_key = 20_000 + proj.quiz.question_index as u64;
        let picture = self
            .parts_focus_element(theme, focus_key, TabFocus::Quiz(focus), window, cx)
            .unwrap_or_else(|| {
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .bg(rgb(theme.canvas_bg))
                    .into_any_element()
            });
        let Some(proj) = &self.project else {
            return div().into_any_element();
        };

        let weak_pick = cx.weak_entity();
        let weak_try_again = cx.weak_entity();
        let weak_show_answer = cx.weak_entity();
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
                            if proj.quiz.pick_choice(&proj.index, choice_idx) {
                                cx.notify();
                            }
                        }
                    });
                }),
                on_try_again: Rc::new(move |_window, cx| {
                    let _ = weak_try_again.update(cx, |this, cx| {
                        if let Some(proj) = this.project.as_mut() {
                            if proj.quiz.try_again() {
                                cx.notify();
                            }
                        }
                    });
                }),
                on_show_answer: Rc::new(move |_window, cx| {
                    let _ = weak_show_answer.update(cx, |this, cx| {
                        if let Some(proj) = this.project.as_mut() {
                            if proj.quiz.show_answer(&proj.index) {
                                sound::play(Moment::Press);
                                cx.notify();
                            }
                        }
                    });
                }),
                on_next: Rc::new(move |_window, cx| {
                    let _ = weak_next.update(cx, |this, cx| {
                        if let Some(proj) = this.project.as_mut() {
                            proj.quiz.next_question(&proj.index);
                        }
                        this.sync_stack_for_quiz();
                        cx.notify();
                    });
                }),
                on_skip: Rc::new(move |_window, cx| {
                    let _ = weak_skip.update(cx, |this, cx| {
                        if let Some(proj) = this.project.as_mut() {
                            sound::play(Moment::Press);
                            proj.quiz.skip_question(&proj.index);
                        }
                        this.sync_stack_for_quiz();
                        cx.notify();
                    });
                }),
                on_restart: Rc::new(move |_window, cx| {
                    let _ = weak_restart.update(cx, |this, cx| {
                        let explained = this
                            .project
                            .as_ref()
                            .and_then(|p| this.parts.picture(&p.root))
                            .and_then(|pic| {
                                pic.features.as_ref().map(|f| f.said.explained.clone())
                            });
                        if let Some(proj) = this.project.as_mut() {
                            sound::play(Moment::Press);
                            proj.quiz.restart_fresh_with_explained(
                                &proj.index,
                                &proj.root,
                                explained.as_ref(),
                            );
                        }
                        this.sync_stack_for_quiz();
                        cx.notify();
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

        workspace(theme, picture, Some(quiz_sheet_el))
    }

    fn render_changes_workspace(
        &mut self,
        theme: &ThemeTokens,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if self
            .project
            .as_ref()
            .is_some_and(|proj| !proj.changes.loaded && !proj.changes.loading)
        {
            self.refresh_changes(None, cx);
        }

        self.ensure_cached_diff_proof();

        let Some(proj) = &self.project else {
            return div().into_any_element();
        };

        let changes_focus = self.build_changes_focus(proj);
        let picture = self
            .parts_focus_element(theme, 30_000, TabFocus::Changes(changes_focus), window, cx)
            .unwrap_or_else(|| {
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .bg(rgb(theme.canvas_bg))
                    .into_any_element()
            });
        let Some(proj) = &self.project else {
            return div().into_any_element();
        };

        let diff_sheet_el = proj.changes.impact.as_ref().and_then(|impact| {
            let selected = proj
                .changes
                .selected_file
                .as_deref()
                .and_then(|sel| impact.changed.iter().find(|f| f.path == sel))?;
            let proof = self.cached_diff_proof.as_ref()?;

            // The agent a copied note is for: the one that explained this
            // project, else the one chosen in the settings.
            let explained_by = self.parts.picture(&proj.root).and_then(|picture| {
                picture
                    .features
                    .as_ref()
                    .map(|features| features.said.explained.agent.clone())
            });
            let note_agent = crate::theme::note_agent(
                explained_by.as_deref(),
                &cx.global::<ThemeStore>().settings,
            );

            let weak_copy = cx.weak_entity();
            let copied_into = note_agent.clone();
            let weak_list = cx.weak_entity();
            let weak_map = cx.weak_entity();
            let weak_open = cx.weak_entity();

            Some(render_diff_sheet(
                DiffSheetProps {
                    selected,
                    proof,
                    copied_notice: proj.changes.copied_notice.as_deref(),
                    agent: &note_agent,
                    theme,
                },
                DiffSheetActions {
                    on_copy_claude_note: Rc::new(move |note, _window, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(note.clone()));
                        let pasted_into = copied_into.clone();
                        let _ = weak_copy.update(cx, |this, cx| {
                            if let Some(proj) = this.project.as_mut() {
                                proj.changes.copied_notice =
                                    Some(format!("copied. paste it into {pasted_into}"));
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
                    on_back: Rc::new(move |_window, cx| {
                        let _ = weak_list.update(cx, |this, cx| {
                            if let Some(proj) = this.project.as_mut() {
                                proj.changes.selected_file = None;
                                proj.changes.copied_notice = None;
                            }
                            this.cached_diff_proof = None;
                            cx.notify();
                        });
                    }),
                },
            ))
        });

        let sheet_gen = self.sheet_anim_gen;
        let diff_sheet_animated = diff_sheet_el.map(|sheet| {
            div()
                .size_full()
                .overflow_hidden()
                .child(div().size_full().child(sheet).with_animation(
                    SharedString::from(format!("diff-sheet-anim-{sheet_gen}")),
                    ease_out_anim(SHEET_TRANSITION_MS),
                    |el, t| el.opacity(0.2 + 0.8 * t).ml(px((1.0 - t) * 12.0)),
                ))
                .into_any_element()
        });

        // Lazy-build the Changes list only when no diff sheet is open.
        let panel = diff_sheet_animated.or_else(|| {
            let can_walk_change = self.parts.shows(&proj.root);
            let found = agent_view::found_agents(cx).unwrap_or(&[]);
            let can_explain_change = !proj.foreign
                && crate::theme::chosen_agent(&cx.global::<ThemeStore>().settings, found).is_some();
            let change_run_now = self.change_run.as_ref().map(|run| run.now());
            let editing = self.agent.editing(agent::now_ms());
            self.changes_list_cache.ensure(
                &proj.index,
                self.changes_gen,
                &proj.changes,
                &editing,
                change_run_now.as_ref(),
            );

            let weak_select = cx.weak_entity();
            let weak_inspect = cx.weak_entity();
            let weak_copy_test = cx.weak_entity();
            let weak_refresh = cx.weak_entity();
            let weak_picker = cx.weak_entity();
            let weak_commit = cx.weak_entity();
            let weak_back = cx.weak_entity();
            let weak_walk = cx.weak_entity();
            let weak_explain = cx.weak_entity();
            let weak_confirm = cx.weak_entity();
            let weak_retry = cx.weak_entity();
            let weak_dismiss = cx.weak_entity();
            let weak_stop = cx.weak_entity();
            let weak_other_agent = cx.weak_entity();

            Some(render_changes_panel(
                ChangesCanvasProps {
                    project_root: &proj.root,
                    state: &proj.changes,
                    cache: &self.changes_list_cache,
                    can_walk_change,
                    can_explain_change,
                    change_run: change_run_now.as_ref(),
                    theme,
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
                                this.cached_diff_proof = None;
                                sound::play(Moment::Select);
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
                                sound::play(Moment::Press);
                                proj.changes.copied_notice = Some(format!("copied {cmd}"));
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
                    on_walk_change: Rc::new(move |_window, cx| {
                        let _ = weak_walk.update(cx, |this, cx| {
                            this.walk_current_change(cx);
                        });
                    }),
                    on_explain_change: Rc::new(move |_window, cx| {
                        let _ = weak_explain.update(cx, |this, cx| {
                            this.begin_change_explain(cx);
                        });
                    }),
                    on_confirm_explain_change: Rc::new(move |_window, cx| {
                        let _ = weak_confirm.update(cx, |this, cx| {
                            this.confirm_change_explain(cx);
                        });
                    }),
                    on_retry_explain_change: Rc::new(move |_window, cx| {
                        let _ = weak_retry.update(cx, |this, cx| {
                            this.retry_change_explain(cx);
                        });
                    }),
                    on_dismiss_explain_change: Rc::new(move |_window, cx| {
                        let _ = weak_dismiss.update(cx, |this, cx| {
                            this.dismiss_change_explain(cx);
                        });
                    }),
                    on_stop_explain_change: Rc::new(move |_window, cx| {
                        let _ = weak_stop.update(cx, |this, cx| {
                            this.stop_change_explain_run(cx);
                        });
                    }),
                    on_other_agent: Rc::new(move |_window, cx| {
                        let _ = weak_other_agent.update(cx, |this, cx| {
                            this.open_agent_screen(cx);
                        });
                    }),
                },
            ))
        });

        workspace(theme, picture, panel)
    }
}

impl Render for ShellWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        #[cfg(test)]
        crate::perf_counters::record_root_render();

        // The first window drawn: an update that waits hears that this app runs.
        crate::updates::center::window_drawn(cx);
        // The picture that gets painted below says again where it is. A
        // screen without one leaves this empty, and a pinch does nothing.
        self.stack.painted_at.set(None);
        // The test keys wait for the list of changes on the Changes tab,
        // for the offer of a catch-up, and for the camera of the Stack.
        let ready_for_keys = self.catch_up_read
            && (self.stack.is_settled() || self.map_flat)
            && self.project.as_ref().is_some_and(|proj| {
                proj.active_tab != ActiveTab::Changes || proj.changes.impact.is_some()
            });
        if ready_for_keys {
            if let Some(keys) = self.test_keys.take() {
                for key in keys.split(',').map(str::trim).filter(|key| !key.is_empty()) {
                    match key.strip_prefix("shift-") {
                        Some(key) => self.press_key(key, true, window, cx),
                        None if key == "escape" => self.go_back_one_level(cx),
                        None if key == "themes" => self.toggle_themes(cx),
                        // A click on "Not now" of the catch-up's offer.
                        None if key == "not-now" => self.catch_up_put_off = true,
                        // A click on "Projects": the project closes.
                        None if key == "projects" => self.return_to_welcome(cx),
                        None => self.press_key(key, false, window, cx),
                    }
                }
            }
        }
        let store = cx.global::<ThemeStore>();
        let theme = store.active.clone();
        let use_glass = store.use_glass;
        let recent_projects = if self.project.is_none() || self.projects_open {
            store.settings.recent_projects.clone()
        } else {
            Vec::new()
        };
        let window_width = f32::from(window.viewport_size().width);
        let compact_width = window_width < RESPONSIVE_STACK_WIDTH;

        // Build top 52px titlebar.
        let project_name = self.project.as_ref().map(|p| p.name.clone());
        let active_tab = self
            .project
            .as_ref()
            .map(|p| p.active_tab)
            .unwrap_or(ActiveTab::Map);
        // What a tab is at (the step, the question, the commit) is said
        // once, in its panel. The title bar only says where the project is.
        let folder_subtitle = self
            .project
            .as_ref()
            .map(ProjectState::active_folder_display);
        let can_back = self.project.as_ref().is_some_and(ProjectState::can_go_back);
        let can_fwd = self
            .project
            .as_ref()
            .is_some_and(ProjectState::can_go_forward);
        let search_open = self.project.as_ref().is_some_and(|p| p.search_open);

        let cli_working_now = cx
            .try_global::<crate::cli_tool::CliToolCenter>()
            .is_some_and(crate::cli_tool::CliToolCenter::working);
        if self.cli_was_working && !cli_working_now {
            let project_root = self.project.as_ref().map(|proj| proj.root.clone());
            agent_view::refresh_agents_for_project(project_root, cx);
        }
        self.cli_was_working = cli_working_now;

        let agent_snapshot = self.agent_snapshot(cx);
        self.sync_agent_shine(agent_snapshot.active_state, window.is_window_active(), cx);
        if self.themes_open {
            let snapshot_for_settings = agent_snapshot.clone();
            self.themes_popover.update(cx, |panel, _| {
                panel.sync_agent_snapshot(snapshot_for_settings);
            });
        }
        let agent_settings_open = self.themes_open
            && !self.themes_closing
            && self.themes_popover.read(cx).active_section() == SettingsSection::Agents;

        let weak_back = cx.weak_entity();
        let weak_fwd = cx.weak_entity();
        let weak_tab = cx.weak_entity();
        let weak_find = cx.weak_entity();
        let weak_projects = cx.weak_entity();
        let weak_themes = cx.weak_entity();
        let weak_agent_settings = cx.weak_entity();
        let weak_agent_hover = cx.weak_entity();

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
                themes_open: self.themes_open && !self.themes_closing,
                projects_open: self.projects_open && !self.projects_closing,
                agent_settings_open,
                search_open: search_open && !self.search_closing,
                compact_width,
                window_width,
                agent_snapshot: &agent_snapshot,
                agent_hovered: self.agent_pill_hovered,
                agent_hover_gen: self.agent_pill_hover_gen,
                agent_shine_gen: self.agent_shine_gen,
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
                        this.toggle_search(window, cx);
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
                on_open_agent_settings: Box::new(move |_window, cx| {
                    let _ = weak_agent_settings.update(cx, |this, cx| {
                        this.open_settings(SettingsSection::Agents, cx);
                    });
                }),
                on_agent_hover: Box::new(move |hovered, _window, cx| {
                    let _ = weak_agent_hover.update(cx, |this, cx| {
                        this.on_agent_pill_hover(hovered, cx);
                    });
                }),
            },
            window,
            cx,
        );

        let visual_camera = self
            .project
            .as_ref()
            .map(|p| p.camera)
            .map(|target| self.step_territory_camera(target, window, cx))
            .unwrap_or_default();

        let tab_gen = self.tab_change_gen;
        let agent_screen = self.agent_screen_element(&theme, window, cx);
        let body = if let Some(screen) = agent_screen {
            workspace(&theme, screen, None)
        } else if let Some(screen) = self.make_yours_element(&theme, window, cx) {
            workspace(&theme, screen, None)
        } else if self.project.is_none() {
            self.render_welcome(&theme, &recent_projects, window, cx)
        } else {
            let workspace = match active_tab {
                ActiveTab::Map => {
                    self.render_map_workspace(&theme, window_width, visual_camera, window, cx)
                }
                ActiveTab::Story => self.render_story_workspace(&theme, window, cx),
                ActiveTab::Quiz => self.render_quiz_workspace(&theme, window, cx),
                ActiveTab::Changes => self.render_changes_workspace(&theme, window, cx),
            };
            div()
                .flex_1()
                .w_full()
                .min_h_0()
                .overflow_hidden()
                .flex()
                .flex_col()
                .children(self.render_scan_over_project(&theme, window, cx))
                .children(self.render_foreign_map_banner(&theme, window, cx))
                .children(self.render_cache_notice_banner(&theme, window, cx))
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

        let mut root = div()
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
            .on_action(cx.listener(|this, _: &OpenFolder, _, cx| {
                this.prompt_open_folder(cx);
            }))
            .on_action(cx.listener(|this, _: &OpenSearch, window, cx| {
                this.open_search(window, cx);
            }))
            .on_action(cx.listener(|this, _: &OpenSettings, _, cx| {
                this.toggle_themes(cx);
            }))
            .on_action(cx.listener(|this, _: &ChooseAgent, _, cx| {
                this.open_agent_screen(cx);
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
                } else if this.parts.selected_screen_id().is_some() {
                    this.parts.selected = None;
                    sound::play(Moment::Select);
                    cx.notify();
                } else if this.ask_bar.open && !this.ask_closing {
                    this.close_ask_bar(window, cx);
                } else {
                    this.go_back_one_level(cx);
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
                this.zoom_picture(Some(0.15), cx);
            }))
            .on_action(cx.listener(|this, _: &ZoomOut, _, cx| {
                this.zoom_picture(Some(-0.15), cx);
            }))
            .on_action(cx.listener(|this, _: &ZoomFit, _, cx| {
                this.zoom_picture(None, cx);
            }))
            .on_drop(cx.listener(|this, paths: &ExternalPaths, _, cx| {
                if let Some(first) = paths.paths().first() {
                    this.handle_dropped_path(first.clone(), cx);
                }
            }))
            .child(toolbar_el)
            .child(body);

        // Live Find search modal overlay.
        if self.project.as_ref().is_some_and(|p| p.search_open) {
            let reduce_motion = platform::reduce_motion_enabled();
            let caret_visible =
                if reduce_motion || !window.is_window_active() || self.search_closing {
                    true
                } else {
                    if !self.search_caret_pending {
                        self.search_caret_pending = true;
                        let gen = self.search_caret_gen;
                        cx.spawn(async move |this, cx| {
                            cx.background_executor()
                                .timer(Duration::from_millis(550))
                                .await;
                            let _ = this.update(cx, |view, cx| {
                                if view.search_caret_gen != gen {
                                    return;
                                }
                                view.search_caret_pending = false;
                                if view.project.as_ref().is_some_and(|p| p.search_open)
                                    && !view.search_closing
                                    && !platform::reduce_motion_enabled()
                                {
                                    view.search_caret_visible = !view.search_caret_visible;
                                    cx.notify();
                                }
                            });
                        })
                        .detach();
                    }
                    self.search_caret_visible
                };
            if let Some(proj) = self.project.as_mut() {
                let ProjectState {
                    index,
                    search_query,
                    search_results,
                    search_selected_idx,
                    ..
                } = proj;
                // Searched once per typed word, not at each drawing.
                let matches = search_results.get(index, search_query);
                let clamped_idx = (*search_selected_idx).min(matches.len().saturating_sub(1));
                let weak_close = cx.weak_entity();
                let weak_select = cx.weak_entity();
                let weak_key = cx.weak_entity();

                root = root.child(render_search_modal(
                    SearchModalProps {
                        query: search_query,
                        matches,
                        selected_idx: clamped_idx,
                        caret_visible,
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
            let recent_rows: Vec<AnyElement> = recent_projects
                .iter()
                .take(6)
                .enumerate()
                .map(|(idx, item)| {
                    let is_current = current_root.as_ref() == Some(&item.path);
                    let path_for_click = item.path.clone();
                    let short_path = abbreviate_path(&item.path);
                    let bg_hex = if is_current {
                        theme.surface_elevated
                    } else {
                        theme.surface_primary
                    };
                    let mut row = glass_card(&theme, bg_hex, 10.0)
                        .id(SharedString::from(format!("projects-popover-item-{idx}")))
                        .w_full()
                        .px(px(11.0))
                        .py(px(9.0))
                        .flex()
                        .flex_col()
                        .gap(px(2.0));
                    if is_current {
                        row = row.cursor_pointer().on_click(cx.listener(
                            |this, _: &ClickEvent, _, cx| {
                                this.close_projects(cx);
                            },
                        ));
                    } else {
                        row = row
                            .cursor_pointer()
                            .hover(|s| s.bg(rgb(theme.surface_elevated)))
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
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(rgb(theme.text_primary))
                                    .child(item.name.clone()),
                            )
                            .children(if is_current {
                                Some(
                                    div()
                                        .flex_shrink_0()
                                        .font_family(FONT_UI_FAMILY)
                                        .text_size(px(11.5))
                                        .font_weight(FontWeight::NORMAL)
                                        .text_color(rgb(theme.accent_outgoing))
                                        .child("you're here")
                                        .into_any_element(),
                                )
                            } else {
                                recent_explain_cue(item.explain_progress).map(|cue| {
                                    let color = match item.explain_progress {
                                        ExplainProgress::Paused => theme.accent_warning,
                                        ExplainProgress::Saved | ExplainProgress::None => {
                                            theme.text_secondary
                                        }
                                    };
                                    div()
                                        .flex_shrink_0()
                                        .font_family(FONT_UI_FAMILY)
                                        .text_size(px(11.5))
                                        .font_weight(FontWeight::NORMAL)
                                        .text_color(rgb(color))
                                        .child(cue)
                                        .into_any_element()
                                })
                            }),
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
                    .top(px(52.0))
                    .left_0()
                    .right_0()
                    .bottom_0()
                    .when(!closing, |el| {
                        el.on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, _, cx| {
                                this.close_projects(cx);
                            }),
                        )
                        .on_scroll_wheel(|_, _, cx| cx.stop_propagation())
                    })
                    .child(
                        glass_panel(
                            &theme,
                            theme.popover_bg,
                            POPOVER_RADIUS,
                            GlassSurfaceTone::Popover,
                        )
                        .id("projects-popover-card")
                        .debug_selector(|| "projects-popover-card".to_string())
                        .absolute()
                        .top(px(0.0))
                        .right(px(96.0))
                        .w(px(330.0))
                        .p(px(14.0))
                        .flex()
                        .flex_col()
                        .gap(px(10.0))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_scroll_wheel(|_, _, cx| cx.stop_propagation())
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
                                        .child("projects"),
                                )
                                .child(
                                    glass_pill(
                                        "projects-welcome-btn",
                                        "Start screen",
                                        GlassPillStyle::Quiet,
                                        PILL_HEIGHT_SWITCH,
                                        theme.popover_bg,
                                        &theme,
                                    )
                                    .on_click(cx.listener(
                                        |this, _: &ClickEvent, _, cx| {
                                            this.projects_open = false;
                                            this.projects_closing = false;
                                            this.return_to_welcome(cx);
                                        },
                                    )),
                                ),
                        )
                        .child(
                            glass_pill(
                                "projects-open-folder-btn",
                                "Open another folder",
                                GlassPillStyle::Main,
                                PILL_HEIGHT_ACTION,
                                theme.popover_bg,
                                &theme,
                            )
                            .w_full()
                            .on_click(cx.listener(
                                |this, _: &ClickEvent, _, cx| {
                                    this.projects_open = false;
                                    this.projects_closing = false;
                                    this.prompt_open_folder(cx);
                                },
                            )),
                        )
                        .child(div().flex().flex_col().gap(px(6.0)).children(recent_rows))
                        .with_animation(
                            anim_id,
                            ease_out_anim(if closing {
                                POPOVER_CLOSE_MS
                            } else {
                                POPOVER_TRANSITION_MS
                            }),
                            move |el, t| {
                                let p = if closing { 1.0 - t } else { t };
                                el.opacity(p).top(px(-8.0 + 8.0 * p))
                            },
                        ),
                    ),
            );
        }

        if let Some(notice) = self.render_update_notice(&theme, cx) {
            root = root.child(notice);
        }

        // Multi-section Settings overlay with smooth open + close transitions.
        // Anchored below the 52px toolbar so clicking toolbar pills (Settings /
        // Agent Logo / Projects / Find) cleanly toggles or switches sections
        // without fighting the backdrop's mouse_down dismiss handler.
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
                    .top(px(52.0))
                    .left_0()
                    .right_0()
                    .bottom_0()
                    .when(!closing, |el| {
                        el.on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, _, cx| {
                                this.close_themes(cx);
                            }),
                        )
                        .on_scroll_wheel(|_, _, cx| cx.stop_propagation())
                    })
                    .child(
                        div()
                            .absolute()
                            .top(px(0.0))
                            .right(px(16.0))
                            .child(self.themes_popover.clone())
                            .with_animation(
                                anim_id,
                                ease_out_anim(if closing {
                                    POPOVER_CLOSE_MS
                                } else {
                                    POPOVER_TRANSITION_MS
                                }),
                                move |el, t| {
                                    let p = if closing { 1.0 - t } else { t };
                                    el.opacity(p).top(px(-8.0 + 8.0 * p))
                                },
                            ),
                    ),
            );
        }

        if let Some(lightbox) = self.render_visual_lightbox(&theme, cx) {
            root = root.child(lightbox);
        }

        root
    }
}

/// The words on the button that leads back to the projects when the open
/// project's folder is gone.
pub(crate) const FOLDER_GONE_BACK: &str = "Back to projects";

/// The thin bar that fills while a project is read.
fn scan_progress_bar(theme: &ThemeTokens, fraction: f32) -> gpui::Div {
    div()
        .w_full()
        .h(px(2.0))
        .rounded_full()
        .bg(rgba(theme.border_subtle))
        .overflow_hidden()
        .child(
            div()
                .h_full()
                .w(relative(fraction.clamp(0.04, 1.0)))
                .rounded_full()
                .bg(rgb(theme.accent_primary)),
        )
}

/// The sentence that says why a project could not be read.
fn scan_error_line(theme: &ThemeTokens, message: &str) -> gpui::Div {
    div()
        .font_family(FONT_UI_FAMILY)
        .text_size(px(13.0))
        .text_color(rgb(theme.accent_danger))
        .child(message.to_string())
}

/// The one plain sentence shown above a building-only project whose map was
/// made by someone else or for another folder.
fn foreign_map_sentence(from_folder: Option<&str>) -> String {
    match from_folder {
        Some(folder) => und_core::trust::from_elsewhere(folder),
        None => und_core::trust::FOREIGN_MAP.to_string(),
    }
}

/// The button words that offer to start fresh on a foreign map.
fn foreign_start_fresh_label(from_folder: Option<&str>) -> &'static str {
    if from_folder.is_some() {
        "Start fresh here"
    } else {
        "Start fresh"
    }
}

/// The "Make a new map" button under the sentence of a broken map, in a
/// row of its own, so the button is as wide as its words.
fn make_new_map_row(theme: &ThemeTokens, cx: &mut Context<ShellWindow>) -> gpui::Div {
    div().flex().child(
        div()
            .id("make-new-map-btn")
            .h(px(34.0))
            .px(px(16.0))
            .rounded_full()
            .border_1()
            .border_color(rgba(theme.border_subtle))
            .flex()
            .items_center()
            .cursor_pointer()
            .hover(|s| s.opacity(0.88))
            .active(|s| s.opacity(0.76))
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.make_new_map(cx);
            }))
            .child(
                div()
                    .font_family(FONT_UI_FAMILY)
                    .text_size(px(13.0))
                    .font_weight(FontWeight::BOLD)
                    .text_color(rgb(theme.text_primary))
                    .child("Make a new map"),
            ),
    )
}

/// The Stack of the Map tab, with the selected file and its connections
/// marked, and the mouse wired to turn, move, zoom and select.
/// What the Stack marks on a tab.
#[allow(dead_code)]
enum StackShows<'a> {
    /// The selected file and the files it is connected with.
    Map,
    /// The files of the stop the Story is at. `near`: they are the stop's
    /// own files, so the camera goes to them and the way to them is lit.
    Story { files: Vec<String>, near: bool },
    /// The file asked about and the choices, with their letters: of
    /// the Quiz tab's questions, or of a catch-up's.
    Quiz(&'a QuizSessionSlot),
    /// The files that were edited, are new, or might be affected.
    Changes,
}

/// The block that shows the file or the function with this id, or the
/// file with this path.
fn block_of(scene: &StackScene, index: &GraphIndex, id: &str) -> Option<String> {
    let path = index
        .node_index(id)
        .and_then(|node| index.file_of(node))
        .and_then(|file| index.nodes()[file].path.clone());
    scene.block_id_of(path.as_deref().unwrap_or(id))
}

/// The number of each choice of the question asked now, with its block.
/// Two choices in one folder block: only the first one is kept.
fn quiz_choice_blocks(
    quiz: &QuizSessionSlot,
    index: &GraphIndex,
    scene: &StackScene,
) -> Vec<(usize, String)> {
    let Some(question) = quiz.current_question().filter(|_| !quiz.finished) else {
        return Vec::new();
    };
    let mut found: Vec<(usize, String)> = Vec::new();
    for (number, choice) in question.choices.iter().enumerate() {
        let block = choice
            .file
            .as_deref()
            .and_then(|file| block_of(scene, index, file))
            .or_else(|| block_of(scene, index, &choice.id));
        if let Some(block) = block.filter(|block| found.iter().all(|(_, other)| other != block)) {
            found.push((number, block));
        }
    }
    found
}

/// Map: the selected file, and the same lists as the panel's "Used by"
/// and "Uses", as blocks.
fn map_marks(proj: &ProjectState, scene: &StackScene) -> StackMarks {
    // A selected function or class marks the block of its file, and a
    // file inside a folder block marks that folder.
    let selected = proj
        .selected_file_id
        .as_deref()
        .and_then(|id| block_of(scene, &proj.index, id));
    let mut marks = StackMarks {
        selected: selected.clone(),
        ..StackMarks::default()
    };
    let detail = proj
        .selected_file_id
        .as_deref()
        .filter(|_| selected.is_some())
        .and_then(|id| proj.index.node_detail(id));
    if let Some(detail) = detail {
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
    marks.pointed = pointed_block(
        scene,
        &proj.index,
        proj.hovered_proof_target_id.as_deref(),
        selected.as_deref(),
    );
    marks
}

/// The block to mark while the pointer is on a line of code that uses
/// another file: the block of that file (`target`, as the code panel
/// reports it), or its folder where a block is a folder. `None` when the
/// pointer is on no such line, when the file has no block, or when it is
/// in the selected block itself. The Flat map lights the same link from
/// the same `target`.
fn pointed_block(
    scene: &StackScene,
    index: &GraphIndex,
    target: Option<&str>,
    selected: Option<&str>,
) -> Option<String> {
    // Without a selected file there is no code panel to point in.
    let selected = selected?;
    block_of(scene, index, target?).filter(|block| block != selected)
}

/// Quiz: the file asked about, and the choices with the letters A to D.
/// After an answer the right choice is green (and highlighted as the selected
/// block) and a wrong pick is red.
fn quiz_marks(quiz: &QuizSessionSlot, index: &GraphIndex, scene: &StackScene) -> StackMarks {
    let mut flags: Vec<StackFlag> = Vec::new();
    if quiz.finished {
        return StackMarks::default();
    }
    let block = |id: &Option<String>| id.as_deref().and_then(|id| block_of(scene, index, id));
    if let Some(asked) = block(&quiz.subject_id) {
        flags.push(StackFlag {
            block: asked,
            sign: FlagSign::Asked,
        });
    }
    let (right, wrong) = (block(&quiz.correct_id), block(&quiz.wrong_id));
    for (number, choice) in quiz_choice_blocks(quiz, index, scene) {
        let letter = char::from(b'A' + number.min(25) as u8);
        let sign = if right.as_ref() == Some(&choice) {
            FlagSign::Right(letter)
        } else if wrong.as_ref() == Some(&choice) {
            FlagSign::Wrong(letter)
        } else {
            FlagSign::Choice(letter)
        };
        if let Some(existing) = flags.iter_mut().find(|flag| flag.block == choice) {
            // If the correct answer shares a folder block with the asked file,
            // upgrade it to `Right` so the answer highlight is never swallowed.
            if matches!(sign, FlagSign::Right(_)) {
                existing.sign = sign;
            }
            continue;
        }
        flags.push(StackFlag {
            block: choice,
            sign,
        });
    }
    StackMarks {
        selected: right,
        flags,
        ..StackMarks::default()
    }
}

/// Changes: the same files as the panel's list, from the same facts. The
/// opened file comes first, so that its name is shown for sure. A deleted
/// file has no block.
fn changes_marks(
    impact: &und_core::impact::Impact,
    opened: Option<&str>,
    scene: &StackScene,
) -> StackMarks {
    let mut flags: Vec<StackFlag> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    let mut add = |path: &str, sign: FlagSign| {
        if let Some(block) = scene.block_id_of(path) {
            if seen.insert(block.clone()) {
                flags.push(StackFlag { block, sign });
            }
        }
    };
    let sign_of = |file: &und_core::impact::ChangedFile| match ChangeKind::of(file.status) {
        ChangeKind::Edited => Some(FlagSign::Edited),
        ChangeKind::New => Some(FlagSign::New),
        ChangeKind::Deleted => None,
    };
    let first = impact
        .changed
        .iter()
        .filter(|file| opened == Some(file.path.as_str()));
    for file in first.chain(impact.changed.iter()) {
        if let Some(sign) = sign_of(file) {
            add(&file.path, sign);
        }
    }
    for file in &impact.affected {
        if !und_core::lang::is_test_path(&file.path) {
            add(&file.path, FlagSign::Affected);
        }
    }
    StackMarks {
        flags,
        ..StackMarks::default()
    }
}

/// Said when a block is pinned. A pin changes what und hands to the
/// agent; it cannot keep the agent from reading other files, and the
/// words must not sound as if it could.
const PIN_NOTICE: &str = "pinned. your agent sees this file first, but it can still read others";

/// The blocks that show a pin: the block of a pinned file (its folder,
/// where a block is a folder), and for a pinned folder its own block or
/// the blocks of the files in it. Each block once.
fn pin_blocks(pins: &Pins, scene: &StackScene) -> Vec<String> {
    let mut blocks: Vec<String> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    let mut add = |block: String| {
        if seen.insert(block.clone()) {
            blocks.push(block);
        }
    };
    for pin in pins.list() {
        if !pin.ends_with('/') {
            if let Some(block) = scene.block_id_of(&pin) {
                add(block);
            }
        } else if scene.find(&pin).is_some() {
            add(pin);
        } else {
            for (_, block) in scene.outline() {
                if in_pinned_folder(&block.id, &pin) {
                    add(block.id.clone());
                }
            }
        }
    }
    blocks
}

/// The blocks of the files a coding agent just read, searched or
/// edited, each with the sign of the newest thing done to it, and how
/// much is left of each sign that is going away. Two files in one
/// folder block: the newer step is kept. A file without a block (not on
/// the map, or deleted) gets no sign.
fn agent_flags(
    agent_did: &[AgentMark],
    scene: &StackScene,
) -> (Vec<StackFlag>, Vec<(String, f32)>) {
    let mut flags: Vec<StackFlag> = Vec::new();
    let mut fading = Vec::new();
    for mark in agent_did {
        let Some(block) = scene.block_id_of(&mark.path) else {
            continue;
        };
        if flags.iter().any(|flag| flag.block == block) {
            continue;
        }
        let sign = match mark.did {
            AgentDid::Read => FlagSign::AgentRead,
            AgentDid::Searched => FlagSign::AgentSearched,
            AgentDid::Edited => FlagSign::AgentEdited,
            AgentDid::Saved => FlagSign::EditedNow,
        };
        if mark.left < 1.0 {
            fading.push((block.clone(), mark.left));
        }
        flags.push(StackFlag { block, sign });
    }
    (flags, fading)
}

/// How many files of a Story stop get their way from the start lit.
const STORY_WAYS: usize = 3;

/// Story: the files of the stop and, when they are the stop's own, the
/// way the program takes from its start to each of them.
fn story_marks(
    proj: &ProjectState,
    files: &[String],
    near: bool,
    scene: &StackScene,
) -> StackMarks {
    let mut flags: Vec<StackFlag> = Vec::new();
    for file in files {
        if let Some(block) = block_of(scene, &proj.index, file) {
            if flags.iter().all(|flag| flag.block != block) {
                flags.push(StackFlag {
                    block,
                    sign: FlagSign::Stop,
                });
            }
        }
    }
    let mut way: Vec<(String, String)> = Vec::new();
    for file in files.iter().take(if near { STORY_WAYS } else { 0 }) {
        let Some(route) = proj.index.route(file, &proj.active_view_id) else {
            continue;
        };
        let mut blocks: Vec<String> = route
            .steps
            .iter()
            .filter_map(|step| block_of(scene, &proj.index, &step.id))
            .collect();
        blocks.dedup();
        for pair in blocks.windows(2) {
            let step = (pair[0].clone(), pair[1].clone());
            if !way.contains(&step) {
                way.push(step);
            }
        }
    }
    StackMarks {
        flags,
        way,
        ..StackMarks::default()
    }
}

/// The Stack of a tab: the same building on every tab, with the marks of
/// that tab. Its clicks arrive in `ShellWindow::stack_released`.
/// What a tab shows on the blocks beside its own signs.
#[derive(Clone, Copy, Default)]
struct Beside<'a> {
    /// What a coding agent just read, searched or edited.
    agent_did: &'a [AgentMark],
    /// The starting points the person pinned, already resolved to block ids.
    pinned: &'a [String],
    /// The blocks with a mark of the understood map.
    known: &'a [(String, Knows)],
}

#[allow(dead_code)]
fn stack_element(
    stack: &mut StackState,
    proj: &ProjectState,
    theme: &ThemeTokens,
    shows: StackShows<'_>,
    beside: Beside<'_>,
    weak: gpui::WeakEntity<ShellWindow>,
    window: &mut Window,
) -> AnyElement {
    let Beside {
        agent_did,
        pinned,
        known,
    } = beside;
    let reduce_motion = platform::reduce_motion_enabled();
    let scene = stack.scene_for(&proj.root, &proj.index);
    let (mut marks, click_hint) = match &shows {
        StackShows::Map => (
            map_marks(proj, &scene),
            "click a block or use the arrow keys",
        ),
        StackShows::Story { files, near } => (
            story_marks(proj, files, *near, &scene),
            "left and right arrows go back and forth",
        ),
        StackShows::Quiz(quiz) => (
            quiz_marks(quiz, &proj.index, &scene),
            // Once answered, a click on a block does nothing more.
            if quiz.answered_id.is_some() || quiz.finished {
                ""
            } else {
                "press A, B, C or D, or click a block"
            },
        ),
        StackShows::Changes => (
            proj.changes
                .impact
                .as_ref()
                .map(|impact| changes_marks(impact, proj.changes.selected_file.as_deref(), &scene))
                .unwrap_or_default(),
            "click a block to see what changed in it",
        ),
    };
    // What the agent just did comes first: a block has one sign, and
    // the newest fact about it is the one to show.
    let (agent_signs, fading) = agent_flags(agent_did, &scene);
    marks.flags.splice(0..0, agent_signs);
    marks.fading = fading;
    // The marks of the understood map are quiet. A file that changed
    // since the person understood it is news, so it comes before a pin;
    // "You know this" comes last of all.
    let known_as = |wanted: Knows, sign: FlagSign| {
        known
            .iter()
            .filter(move |(_, knows)| *knows == wanted)
            .map(move |(block, _)| StackFlag {
                block: block.clone(),
                sign,
            })
    };
    marks
        .flags
        .extend(known_as(Knows::Changed, FlagSign::KnownChanged));
    // A pin is a quiet sign too: any sign of a tab or of the agent wins.
    if !pinned.is_empty() {
        marks
            .flags
            .extend(pinned.iter().cloned().map(|block| StackFlag {
                block,
                sign: FlagSign::Pinned,
            }));
    }
    marks.flags.extend(known_as(Knows::Now, FlagSign::Known));
    marks.hovered = stack.cursor.clone().or_else(|| stack.hovered.clone());

    // The Story goes to the files of its stop and the Quiz to the files
    // of its question (focusing on the correct answer block once answered).
    // The other tabs show the whole building.
    let goes_near = match &shows {
        StackShows::Story { near, .. } => *near,
        StackShows::Quiz(_) => true,
        StackShows::Map | StackShows::Changes => false,
    };
    let near: Vec<String> = match &shows {
        StackShows::Quiz(quiz) if quiz.correct_id.is_some() => {
            let mut focus = Vec::new();
            if let Some(selected) = marks.selected.clone() {
                focus.push(selected);
            }
            for flag in &marks.flags {
                if matches!(flag.sign, FlagSign::Asked | FlagSign::Right(_))
                    && !focus.contains(&flag.block)
                {
                    focus.push(flag.block.clone());
                }
            }
            focus
        }
        _ => marks.flags.iter().map(|flag| flag.block.clone()).collect(),
    };
    stack.look_at((goes_near && !near.is_empty()).then_some(near));
    stack.settle_look(!reduce_motion);
    // The user moved the picture away from what the panel talks about:
    // one click brings it back.
    let look_back = stack.left_its_look().then_some(match &shows {
        StackShows::Quiz(_) => "Back to the question",
        _ => "Go back",
    });
    // A sign of the agent that gets weaker is drawn again and again.
    let sign_fades = agent_did.iter().any(|mark| mark.fading);
    if stack.keeps_moving(reduce_motion) || sign_fades {
        crate::anim::request_next_frame_weak(window, weak.clone(), "stack_animation");
    }

    let (on_back, on_look_back, on_legend) = (weak.clone(), weak.clone(), weak.clone());
    let legend_open = stack.legend_open(f32::from(window.viewport_size().width));
    marks.block_beats = stack.block_beats(reduce_motion);
    marks.reduce_motion = reduce_motion;
    let (on_press, on_move, on_release, on_scroll) =
        (weak.clone(), weak.clone(), weak.clone(), weak);
    div()
        .flex_1()
        .min_w_0()
        .h_full()
        .flex()
        .debug_selector(|| "canvas-mode-stack".to_string())
        .child(render_stack_canvas(StackCanvasProps {
            scene,
            camera: stack.camera_now(reduce_motion),
            theme,
            marks,
            folder: stack.opened_folder().map(str::to_string),
            frame: stack.frame.clone(),
            painted_at: stack.painted_at.clone(),
            log: stack.log.clone(),
            labels: true,
            click_hint,
            look_back,
            legend_open,
            actions: StackActions {
                on_look_back: Rc::new(move |_window, cx| {
                    let _ = on_look_back.update(cx, |this, cx| {
                        this.stack.look_again(!platform::reduce_motion_enabled());
                        cx.notify();
                    });
                }),
                on_legend: Rc::new(move |_window, cx| {
                    let _ = on_legend.update(cx, |this, cx| {
                        this.stack.legend = Some(!legend_open);
                        cx.notify();
                    });
                }),
                on_back: Rc::new(move |_window, cx| {
                    let _ = on_back.update(cx, |this, cx| {
                        this.stack.close_folder();
                        this.remember_stack_folders();
                        cx.notify();
                    });
                }),
                on_press: Rc::new(move |position, _window, cx| {
                    let _ = on_press.update(cx, |this, cx| {
                        this.stack.press(position);
                        cx.notify();
                    });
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
        }))
        .into_any_element()
}

/// Below this window width the Welcome building hides and the text centers.
const WELCOME_TWO_COLUMN_WIDTH: f32 = 900.0;
/// At most this many recent projects are listed on the Welcome screen.
const WELCOME_RECENT_ROWS: usize = 5;
/// The Welcome building groups files by folder above this many blocks.
const WELCOME_STACK_MAX_BLOCKS: usize = 400;
/// Faces of the made-up building shown before any project was opened.
const WELCOME_SAMPLE_FACES: usize = 150;
/// How fast the Welcome building turns, in degrees a second.
const WELCOME_SPIN_SPEED: f32 = 7.0;

/// The building on the Welcome screen and how the user turned it.
struct WelcomeStack {
    scene: Option<Rc<StackScene>>,
    /// The project the scene was built from, `None` for the made-up one.
    built_for: Option<PathBuf>,
    turn: f32,
    tilt: f32,
    drag_from: Option<Point<Pixels>>,
    started: Instant,
    /// Changes each time a new scene arrives, so it fades in again.
    shown_gen: u64,
}

impl WelcomeStack {
    fn new() -> Self {
        Self {
            scene: None,
            built_for: None,
            turn: 32.0,
            tilt: 27.0,
            drag_from: None,
            started: crate::clock::now(),
            shown_gen: 0,
        }
    }
}

/// Seconds since 1970 (UTC).
fn unix_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Derives `ExplainProgress` strictly from an in-memory `PartsPicture` (zero
/// disk/SQLite I/O). While a project explain run is still in progress and some
/// shown features lack a way, reports `Paused` so an interrupted session is
/// accurately remembered as partly explained.
fn explain_progress_of(
    picture: Option<&PartsPicture>,
    foreign: bool,
    running: bool,
) -> ExplainProgress {
    if foreign {
        return ExplainProgress::None;
    }
    let Some(picture) = picture else {
        return ExplainProgress::None;
    };
    if picture.foreign {
        return ExplainProgress::None;
    }
    let Some(features) = picture.features.as_ref() else {
        return ExplainProgress::None;
    };
    if !picture.stopped_missing.is_empty() {
        return ExplainProgress::Paused;
    }
    if running
        && features
            .said
            .explained
            .features
            .iter()
            .any(|f| !f.hidden && !f.gone && f.body.way.is_empty())
    {
        return ExplainProgress::Paused;
    }
    ExplainProgress::Saved
}

/// Plain lowercase progress cue for a recent project row, or `None` when
/// unexplained.
pub(crate) fn recent_explain_cue(progress: ExplainProgress) -> Option<&'static str> {
    match progress {
        ExplainProgress::None => None,
        ExplainProgress::Saved => Some("explained"),
        ExplainProgress::Paused => Some("partly explained"),
    }
}

/// Right-hand inline text parts for a Welcome recent row: `(cue, time_tail)`.
/// When both exist, `time_tail` begins with `", "` so it reads
/// `"explained, 2 hours ago"` or `"partly explained, 2 hours ago"`.
pub(crate) fn recent_row_meta(
    progress: ExplainProgress,
    opened_at: Option<u64>,
    now: u64,
) -> (Option<&'static str>, Option<String>) {
    let cue = recent_explain_cue(progress);
    let ago = opened_at.map(|at| format_opened_ago(at, now));
    match (cue, ago) {
        (Some(cue), Some(ago)) => (Some(cue), Some(format!(", {ago}"))),
        (cue, ago) => (cue, ago),
    }
}

/// When a project was opened, in plain words: "Just now", "5 minutes ago",
/// "2 hours ago", "Yesterday", "3 days ago", or a date such as "Nov 21".
fn format_opened_ago(opened_at: u64, now: u64) -> String {
    let ago = now.saturating_sub(opened_at);
    let plural = |n: u64, unit: &str| {
        if n == 1 {
            format!("1 {unit} ago")
        } else {
            format!("{n} {unit}s ago")
        }
    };
    match ago {
        0..=59 => "just now".to_string(),
        60..=3_599 => plural(ago / 60, "minute"),
        3_600..=86_399 => plural(ago / 3_600, "hour"),
        86_400..=172_799 => "yesterday".to_string(),
        172_800..=604_799 => format!("{} days ago", ago / 86_400),
        _ => {
            // Days since 1970 to a calendar date (Howard Hinnant's method).
            let days = (opened_at / 86_400) as i64 + 719_468;
            let era = days.div_euclid(146_097);
            let doe = days - era * 146_097;
            let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
            let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
            let mp = (5 * doy + 2) / 153;
            let day = doy - (153 * mp + 2) / 5 + 1;
            let month = if mp < 10 { mp + 3 } else { mp - 9 };
            const MONTHS: [&str; 12] = [
                "jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec",
            ];
            format!("{} {day}", MONTHS[(month - 1) as usize])
        }
    }
}

fn format_scan_progress(progress: ScanProgress) -> (String, f32) {
    match progress {
        ScanProgress::Reading { done, total } => {
            if total == 0 {
                ("reading files".to_string(), 0.25)
            } else {
                let frac = 0.1 + 0.72 * (done as f32 / total as f32);
                (format!("reading {done} of {total} files"), frac)
            }
        }
        ScanProgress::Linking => ("finding which file uses which".to_string(), 0.88),
        ScanProgress::Saving => ("saving the map".to_string(), 0.96),
    }
}

fn folder_display_name(path: &Path) -> String {
    path.file_name()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
        .unwrap_or_else(|| path.display().to_string())
}

/// The longest summary line of a row in the Welcome list, in characters.
/// The list is 440 px wide, and about this many letters of its text fit.
const WELCOME_SUMMARY_CHARS: usize = 66;

/// The lowest window that shows the summary lines. Five rows with a summary
/// are 100 px higher than five rows without one.
const WELCOME_SUMMARY_MIN_HEIGHT: f32 = 620.0;

/// The summary shown under a recent project's name, as one line. `None`
/// when the project has no summary, or when the summary says only what the
/// row shows already (the name or the folder).
fn recent_summary_line(project: &RecentProject) -> Option<String> {
    // A summary with line breaks or runs of spaces becomes one line.
    let line = project
        .summary
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    // A summary saved before the app's own words is turned into them.
    let line = crate::state::summary_in_the_apps_voice(&line);
    if line.is_empty() {
        return None;
    }
    let same = |shown: &str| line.eq_ignore_ascii_case(shown.trim());
    if same(&project.name)
        || same(&abbreviate_path(&project.path))
        || same(&project.path.display().to_string())
    {
        return None;
    }
    Some(cut_with_dots(&line, WELCOME_SUMMARY_CHARS))
}

/// `line` in at most `limit` characters. A line that is too long is cut
/// after a whole word and ends with "…".
fn cut_with_dots(line: &str, limit: usize) -> String {
    if line.chars().count() <= limit {
        return line.to_string();
    }
    // One place is kept for the "…".
    let keep = limit.saturating_sub(1);
    let kept: String = line.chars().take(keep).collect();
    let cut_inside_a_word = line.chars().nth(keep).is_some_and(|next| next != ' ');
    let whole_words = match kept.rfind(' ') {
        Some(space) if cut_inside_a_word => &kept[..space],
        // One long word with no space: it is cut where the room ends.
        _ => kept.as_str(),
    };
    let tidy = whole_words.trim_end_matches([' ', ',', ';', ':', '.']);
    format!("{tidy}\u{2026}")
}

fn abbreviate_path(path: &Path) -> String {
    if let Some(home) = dirs::home_dir() {
        if let Ok(rel) = path.strip_prefix(&home) {
            return format!("~/{}", rel.display());
        }
    }
    path.display().to_string()
}

/// What the welcome screen says when a project's map cannot be read as
/// a map. The button under it makes a new one.
const BROKEN_MAP_TEXT: &str = "und's map of this project is broken, so it can't be read. a copy that stopped halfway, a full disk or another program can do that. a new map is made from the code, but the features, names and notes in the old one are lost";

/// Helper used by `main.rs` to open a new ShellWindow with consistent cross-platform options.
#[cfg(any(test, target_os = "macos"))]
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
        let scene = match picture.features.as_ref() {
            Some(features) if self.parts.shows_by_feature() => &features.scene,
            _ => &picture.scene,
        };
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

    /// QA harness helper: enters by-feature mode (when needed) and starts walking
    /// the lead explained feature on the Map tab.
    pub(crate) fn qa_start_feature_walk(&mut self, cx: &mut Context<Self>) -> bool {
        use crate::canvas::parts_frame::ActionKey;
        if !self.parts.shows_by_feature() {
            let _ = self.parts.show_by_feature();
        }
        let started = self.parts.run_feature_action(ActionKey::Walk);
        if started {
            self.show_walk_code = false;
            cx.notify();
        }
        started
    }

    /// QA harness helper: toggles the layered `Show code` / `Hide code` state
    /// during a feature walkthrough.
    pub(crate) fn qa_set_walk_code(&mut self, show: bool, cx: &mut Context<Self>) {
        self.show_walk_code = show;
        cx.notify();
    }

    /// QA harness helper: exits an active walkthrough cleanly.
    pub(crate) fn qa_stop_walk(&mut self, cx: &mut Context<Self>) {
        self.parts.leave(false);
        self.show_walk_code = false;
        self.parts.hide_walk_tray = false;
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

#[cfg(test)]
impl ShellWindow {
    /// Returns `(search_open, search_closing, projects_open, projects_closing,
    /// themes_open, themes_closing, agent_settings_open)` for overlay switching QA.
    pub(crate) fn qa_overlay_flags(&self, cx: &App) -> (bool, bool, bool, bool, bool, bool, bool) {
        let search_open = self.project.as_ref().is_some_and(|p| p.search_open);
        let agent_settings_open = self.themes_open
            && !self.themes_closing
            && self.themes_popover.read(cx).active_section() == SettingsSection::Agents;
        (
            search_open,
            self.search_closing,
            self.projects_open,
            self.projects_closing,
            self.themes_open,
            self.themes_closing,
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
        let scene = match picture.features.as_ref() {
            Some(features) if self.parts.shows_by_feature() => &features.scene,
            _ => &picture.scene,
        };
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
        self.ask_bar.open && !self.ask_closing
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
        let view = cx.new(|cx| {
            ShellWindow::new(
                initial_path,
                open_themes_on_start,
                launch_overrides,
                window,
                cx,
            )
        });
        // A window that closes stops its own agent; the app may go on
        // with other windows (`crate::quit`).
        let weak = view.downgrade();
        window.on_window_should_close(cx, move |_, cx| {
            let _ = weak.update(cx, |this, _| this.stop_explain());
            true
        });
        view
    })?;
    Ok(())
}

/// What a pinch does to the picture. `magnification` is what macOS
/// reports: 0.1 asks for 10% nearer. The answer is the step to zoom by,
/// with the same limit as one step of Cmd with scrolling. `None` when the
/// pinch is not for the picture: the pointer is somewhere else, or a
/// panel that covers the picture is open.
fn pinch_step(magnification: f32, over_picture: bool, covered: bool) -> Option<f32> {
    if !over_picture || covered || !magnification.is_finite() || magnification.abs() < 0.0005 {
        return None;
    }
    Some(magnification.clamp(-0.18, 0.18))
}

pub(crate) mod agent_view;
mod explain_view;
mod make_yours_view;
mod parts_view;
mod screens_view;
mod ways_view;

#[cfg(test)]
mod perf_window_tests;
#[cfg(test)]
mod window_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use und_core::extract::extract;
    use und_core::impact::{AffectedFile, ChangeStatus, ChangedFile, Impact};
    use und_core::lang::{classify, FileClass};
    use und_core::rehearse::{Choice, Question};
    use und_core::resolve::{build_graph, ProjectFile};

    /// A project of five files, and its building with one block a file.
    fn sample() -> (GraphIndex, StackScene) {
        let sources = [
            ("ui/src/main.tsx", "import { App } from './App';\nApp();\n"),
            (
                "ui/src/App.tsx",
                "import { Quiz } from './Quiz';\nexport function App() { return <Quiz />; }\n",
            ),
            (
                "ui/src/Quiz.tsx",
                "import { load } from './api';\nexport function Quiz() { load(); return null; }\n",
            ),
            ("ui/src/api.ts", "export function load() { return 1; }\n"),
            ("ui/src/cache.ts", "export function keep() { return 2; }\n"),
        ];
        let files: Vec<ProjectFile> = sources
            .iter()
            .map(|(path, src)| {
                let class = classify(path).unwrap();
                let facts = match class {
                    FileClass::Code(_, g) => Some(extract(g, src).unwrap()),
                    _ => None,
                };
                ProjectFile {
                    path: path.to_string(),
                    class,
                    facts,
                    loc: Some(src.lines().count() as u32),
                }
            })
            .collect();
        let graph = build_graph(Path::new("/tmp/sample-und-marks"), &files).graph;
        let index = GraphIndex::new(graph);
        let scene = build_stack(&index, None, 400);
        (index, scene)
    }

    fn signs(marks: &StackMarks) -> Vec<(&str, FlagSign)> {
        marks
            .flags
            .iter()
            .map(|flag| (flag.block.as_str(), flag.sign))
            .collect()
    }

    fn changed(path: &str, status: ChangeStatus) -> ChangedFile {
        ChangedFile {
            path: path.to_string(),
            status,
            layer: None,
            in_map: status != ChangeStatus::Deleted,
            symbols: Vec::new(),
            whole_file: true,
            added_lines: 1,
            deleted_lines: 0,
            diff_hunks: Vec::new(),
        }
    }

    #[test]
    fn a_line_of_code_marks_the_block_of_the_file_it_leads_to() {
        let (index, scene) = sample();
        let selected = Some("ui/src/Quiz.tsx");
        // The pointer is on `import { load } from './api'`.
        assert_eq!(
            pointed_block(&scene, &index, Some("ui/src/api.ts"), selected).as_deref(),
            Some("ui/src/api.ts")
        );
        // It left the line: the mark goes away.
        assert_eq!(pointed_block(&scene, &index, None, selected), None);
        // A file that has no block on the Stack gets no mark.
        assert_eq!(
            pointed_block(&scene, &index, Some("ui/src/gone.ts"), selected),
            None
        );
        // A line that leads into the selected block itself: nothing to light.
        assert_eq!(
            pointed_block(&scene, &index, Some("ui/src/Quiz.tsx"), selected),
            None
        );
        // No selected file: no code panel, so nothing can be pointed at.
        assert_eq!(
            pointed_block(&scene, &index, Some("ui/src/api.ts"), None),
            None
        );
    }

    #[test]
    fn a_known_file_marks_its_block_and_says_when_the_file_changed() {
        let (_, scene) = sample();
        let mut understood = Understood::default();
        understood.know("ui/src/api.ts", "h1");
        understood.know("ui/src/cache.ts", "h2");
        // A file that is no longer on the map has no block to mark.
        understood.know("ui/src/gone.ts", "h3");
        let mut hashes: HashMap<String, String> = [
            ("ui/src/api.ts", "h1"),
            ("ui/src/cache.ts", "h2"),
            ("ui/src/gone.ts", "h3"),
        ]
        .into_iter()
        .map(|(path, hash)| (path.to_string(), hash.to_string()))
        .collect();
        let marks = |hashes: &HashMap<String, String>| {
            let mut blocks = catchup::known_blocks(&understood, hashes, &scene);
            blocks.sort_by(|a, b| a.0.cmp(&b.0));
            blocks
        };
        assert_eq!(
            marks(&hashes),
            [
                ("ui/src/api.ts".to_string(), Knows::Now),
                ("ui/src/cache.ts".to_string(), Knows::Now),
            ]
        );
        // The file is edited: its hash differs, and the mark says so.
        hashes.insert("ui/src/api.ts".to_string(), "other".to_string());
        assert_eq!(
            marks(&hashes),
            [
                ("ui/src/api.ts".to_string(), Knows::Changed),
                ("ui/src/cache.ts".to_string(), Knows::Now),
            ]
        );
    }

    #[test]
    fn a_pin_shows_on_the_block_of_its_file_and_a_folder_pin_on_each_file_in_it() {
        let (_, scene) = sample();
        let ids: Vec<String> = scene.outline().map(|(_, block)| block.id.clone()).collect();
        let file = ids
            .iter()
            .find(|id| id.contains('/'))
            .expect("a file in a folder");
        let folder = format!("{}/", file.rsplit_once('/').unwrap().0);
        let mut inside: Vec<String> = ids
            .iter()
            .filter(|id| in_pinned_folder(id, &folder))
            .cloned()
            .collect();
        inside.sort();

        let mut pins = Pins::default();
        pins.add(file);
        pins.add("no/such/file.ts");
        assert_eq!(pin_blocks(&pins, &scene), std::slice::from_ref(file));

        // The folder holds that file too: it is named once.
        pins.add(&folder);
        let mut shown = pin_blocks(&pins, &scene);
        shown.sort();
        assert_eq!(shown, inside);
    }

    #[test]
    fn the_agent_marks_the_block_of_each_file_with_what_it_did_last() {
        let (_, scene) = sample();
        let block = scene.floors.iter().flat_map(|floor| &floor.blocks).next();
        let path = block.expect("the sample has a block").id.clone();
        let mark = |path: &str, did: AgentDid, left: f32| AgentMark {
            path: path.to_string(),
            did,
            left,
            fading: left < 1.0,
        };
        let (flags, fading) = agent_flags(
            &[
                mark(&path, AgentDid::Edited, 0.5),
                // An older step in the same file, and a file not on the map.
                mark(&path, AgentDid::Read, 1.0),
                mark("no/such/file.ts", AgentDid::Searched, 1.0),
            ],
            &scene,
        );
        let signs: Vec<(&str, FlagSign)> = flags
            .iter()
            .map(|flag| (flag.block.as_str(), flag.sign))
            .collect();
        assert_eq!(signs, [(path.as_str(), FlagSign::AgentEdited)]);
        assert_eq!(fading, [(path.clone(), 0.5)]);
    }

    #[test]
    fn changes_mark_the_files_of_the_list_and_no_others() {
        let (_, scene) = sample();
        let affected = |path: &str| AffectedFile {
            path: path.to_string(),
            layer: None,
            symbols: Vec::new(),
            uses: Vec::new(),
            imports: vec!["ui/src/api.ts".to_string()],
        };
        let impact = Impact {
            since: "HEAD".to_string(),
            changed: vec![
                changed("ui/src/api.ts", ChangeStatus::Modified),
                changed("ui/src/cache.ts", ChangeStatus::Added),
                // A deleted file has no block.
                changed("ui/src/old.ts", ChangeStatus::Deleted),
            ],
            // A test is listed under "Tests to run", not as affected.
            affected: vec![affected("ui/src/Quiz.tsx"), affected("ui/src/api.test.ts")],
            tests: vec!["ui/src/api.test.ts".to_string()],
        };
        assert_eq!(
            signs(&changes_marks(&impact, None, &scene)),
            [
                ("ui/src/api.ts", FlagSign::Edited),
                ("ui/src/cache.ts", FlagSign::New),
                ("ui/src/Quiz.tsx", FlagSign::Affected),
            ]
        );
        // The opened file comes first, so that its name is shown for sure.
        let opened = changes_marks(&impact, Some("ui/src/cache.ts"), &scene);
        assert_eq!(signs(&opened)[0], ("ui/src/cache.ts", FlagSign::New));
        assert_eq!(opened.flags.len(), 3);
    }

    #[test]
    fn the_quiz_marks_the_asked_file_and_the_choices_with_letters() {
        let (index, scene) = sample();
        let choice = |path: &str| Choice {
            label: path.to_string(),
            id: path.to_string(),
            file: Some(path.to_string()),
        };
        let question = Question {
            kind: "imports",
            prompt: "Which file does Quiz use?".to_string(),
            choices: vec![
                choice("ui/src/main.tsx"),
                choice("ui/src/api.ts"),
                choice("ui/src/cache.ts"),
                choice("ui/src/App.tsx"),
            ],
            answer: 1,
            explanation: String::new(),
            node: "ui/src/Quiz.tsx".to_string(),
            view: String::new(),
        };
        let mut quiz = QuizSessionSlot::default();
        quiz.load_questions(&index, 1, vec![question]);
        assert_eq!(
            signs(&quiz_marks(&quiz, &index, &scene)),
            [
                ("ui/src/Quiz.tsx", FlagSign::Asked),
                ("ui/src/main.tsx", FlagSign::Choice('A')),
                ("ui/src/api.ts", FlagSign::Choice('B')),
                ("ui/src/cache.ts", FlagSign::Choice('C')),
                ("ui/src/App.tsx", FlagSign::Choice('D')),
            ]
        );
        // The block of a choice is the choice a click on it gives.
        assert_eq!(
            quiz_choice_blocks(&quiz, &index, &scene)[2],
            (2, "ui/src/cache.ts".to_string())
        );

        // A wrong first pick: the pick is red, and the right choice is not
        // given away while a second try is open.
        assert!(quiz.pick_choice(&index, 3));
        let tried = quiz_marks(&quiz, &index, &scene);
        assert_eq!(signs(&tried)[2], ("ui/src/api.ts", FlagSign::Choice('B')));
        assert_eq!(signs(&tried)[4], ("ui/src/App.tsx", FlagSign::Wrong('D')));

        // "Show the answer": the pick is red and the right choice green.
        assert!(quiz.show_answer(&index));
        let after = quiz_marks(&quiz, &index, &scene);
        assert_eq!(signs(&after)[2], ("ui/src/api.ts", FlagSign::Right('B')));
        assert_eq!(signs(&after)[4], ("ui/src/App.tsx", FlagSign::Wrong('D')));
    }

    fn recent(name: &str, summary: &str) -> RecentProject {
        RecentProject {
            path: PathBuf::from("/work/shop"),
            name: name.to_string(),
            summary: summary.to_string(),
            file_count: 12,
            code_file_count: 9,
            opened_at: None,
            explain_progress: ExplainProgress::None,
        }
    }

    #[test]
    fn welcome_recent_row_meta_formats_inline_progress_and_time() {
        let now = 1_764_507_200;
        let two_hours_ago = now - 7_200;
        assert_eq!(
            recent_row_meta(ExplainProgress::None, Some(two_hours_ago), now),
            (None, Some("2 hours ago".to_string()))
        );
        assert_eq!(
            recent_row_meta(ExplainProgress::None, None, now),
            (None, None)
        );
        assert_eq!(
            recent_row_meta(ExplainProgress::Saved, Some(two_hours_ago), now),
            (Some("explained"), Some(", 2 hours ago".to_string()))
        );
        assert_eq!(
            recent_row_meta(ExplainProgress::Saved, None, now),
            (Some("explained"), None)
        );
        assert_eq!(
            recent_row_meta(ExplainProgress::Paused, Some(two_hours_ago), now),
            (Some("partly explained"), Some(", 2 hours ago".to_string()))
        );
        assert_eq!(
            recent_row_meta(ExplainProgress::Paused, None, now),
            (Some("partly explained"), None)
        );
    }

    #[test]
    fn a_recent_project_shows_its_summary_in_one_line() {
        // A short summary is shown as it is.
        assert_eq!(
            recent_summary_line(&recent("shop", "it has a web app made with React")).as_deref(),
            Some("it has a web app made with React")
        );
        // One saved before the app's own words is shown in them.
        assert_eq!(
            recent_summary_line(&recent("shop", "It holds a web app made with React.")).as_deref(),
            Some("it has a web app made with React")
        );
        // Line breaks and runs of spaces become single spaces.
        assert_eq!(
            recent_summary_line(&recent("shop", "  it has\n a   server\n")).as_deref(),
            Some("it has a server")
        );
        // A long summary is cut after a whole word, with "…" at the end.
        let long = "it has a web app made with React, a server made with FastAPI and machine-learning code made with PyTorch";
        let line = recent_summary_line(&recent("shop", long)).unwrap();
        assert_eq!(
            line,
            "it has a web app made with React, a server made with FastAPI and…"
        );
        assert!(line.chars().count() <= WELCOME_SUMMARY_CHARS);
    }

    #[test]
    fn a_recent_project_without_a_summary_gets_no_summary_line() {
        assert_eq!(recent_summary_line(&recent("shop", "")), None);
        assert_eq!(recent_summary_line(&recent("shop", " \n ")), None);
    }

    #[test]
    fn a_summary_that_repeats_the_row_is_not_shown() {
        // The name and the folder are in the row already.
        assert_eq!(recent_summary_line(&recent("shop", "Shop")), None);
        assert_eq!(recent_summary_line(&recent("shop", "/work/shop")), None);
        assert!(recent_summary_line(&recent("shop", "A shop for books.")).is_some());
    }

    #[test]
    fn cuts_a_long_line_after_a_whole_word() {
        assert_eq!(cut_with_dots("one two three", 13), "one two three");
        // "one two t" does not fit a whole third word: back to "one two".
        assert_eq!(cut_with_dots("one two three", 10), "one two…");
        // The cut falls right after a word: the word stays.
        assert_eq!(cut_with_dots("one two three", 8), "one two…");
        // No comma or period is left before the "…".
        assert_eq!(cut_with_dots("one, two, three", 10), "one, two…");
        assert_eq!(cut_with_dots("one. two three", 6), "one…");
        // One long word with no space is cut where the room ends.
        assert_eq!(cut_with_dots("abcdefghij", 5), "abcd…");
        // Letters outside English count as one character each.
        assert_eq!(cut_with_dots("über größe maß", 11), "über größe…");
        for limit in 1..20 {
            assert!(
                cut_with_dots("one two three four five", limit)
                    .chars()
                    .count()
                    <= limit
            );
        }
    }

    #[test]
    fn says_when_a_project_was_opened_in_plain_words() {
        let now = 1_764_500_000;
        assert_eq!(format_opened_ago(now - 10, now), "just now");
        assert_eq!(format_opened_ago(now - 60, now), "1 minute ago");
        assert_eq!(format_opened_ago(now - 2 * 3_600, now), "2 hours ago");
        assert_eq!(format_opened_ago(now - 30 * 3_600, now), "yesterday");
        assert_eq!(format_opened_ago(now - 3 * 86_400, now), "3 days ago");
        // 2025-11-21 12:00 UTC
        assert_eq!(format_opened_ago(1_763_726_400, now), "nov 21");
    }

    #[test]
    fn formats_scan_progress_plainly_without_punctuation_clutter() {
        let (label, frac) = format_scan_progress(ScanProgress::Reading {
            done: 200,
            total: 400,
        });
        assert_eq!(label, "reading 200 of 400 files");
        assert!(frac > 0.4 && frac < 0.6);

        let (linking, link_frac) = format_scan_progress(ScanProgress::Linking);
        assert_eq!(linking, "finding which file uses which");
        assert!(link_frac > frac);
    }

    #[test]
    fn a_pinch_over_the_picture_zooms_by_what_the_fingers_ask() {
        assert_eq!(pinch_step(0.1, true, false), Some(0.1));
        assert_eq!(pinch_step(-0.1, true, false), Some(-0.1));
    }

    #[test]
    fn one_pinch_step_is_no_bigger_than_one_step_of_scrolling() {
        assert_eq!(pinch_step(3.0, true, false), Some(0.18));
        assert_eq!(pinch_step(-3.0, true, false), Some(-0.18));
    }

    #[test]
    fn a_pinch_that_is_not_for_the_picture_does_nothing() {
        // The pointer is over a panel beside the picture.
        assert_eq!(pinch_step(0.1, false, false), None);
        // "Find a file", Themes or Projects is open over the picture.
        assert_eq!(pinch_step(0.1, true, true), None);
        // Fingers that rest on the trackpad report almost nothing.
        assert_eq!(pinch_step(0.0, true, false), None);
        assert_eq!(pinch_step(f32::NAN, true, false), None);
    }

    #[test]
    fn a_pinch_zooms_the_flat_map_by_a_share_and_stays_in_its_limits() {
        let mut camera = CameraState::default();
        camera.zoom_by(0.1);
        assert!((camera.zoom - 1.1).abs() < 0.001);
        camera.zoom_by(-0.1);
        assert!((camera.zoom - 0.99).abs() < 0.001);
        for _ in 0..40 {
            camera.zoom_by(0.18);
        }
        assert_eq!(camera.zoom, CameraState::MAX_ZOOM);
        for _ in 0..40 {
            camera.zoom_by(-0.18);
        }
        assert_eq!(camera.zoom, CameraState::MIN_ZOOM);
    }

    #[test]
    fn stack_state_place_of_returns_none_before_first_paint() {
        let stack = StackState::new(crate::canvas::stack::StackSettings::from_env());
        assert!(stack.place_of("src/main.rs").is_none());
    }
}
