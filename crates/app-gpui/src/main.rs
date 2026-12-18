//! Entry point for the cross-platform `und` GPUI desktop application.
//!
//! Boots GPUI with embedded `UndAssets`, registers bundled B612 and
//! JetBrains Mono fonts, initializes persisted theme settings synchronized with
//! the OS appearance, binds cross-platform `secondary-*` shortcuts, and opens
//! either the Welcome window or a scanned project window.

mod agent;
mod anim;
mod assets;
mod canvas;
mod catchup;
mod cli_tool;
mod clock;
mod config;
#[cfg(test)]
mod perf_counters;
#[cfg(test)]
mod perf_guards;
mod platform;
#[cfg(any(test, feature = "qa-capture"))]
mod qa;
mod quit;
mod sound;
mod state;
mod syntax;
mod theme;
mod theme_import;
mod updates;
mod views;
mod watch;

use std::path::PathBuf;

use gpui::{actions, App, Application, KeyBinding, Menu, MenuItem};

use crate::assets::UndAssets;
use crate::state::{ActiveTab, LaunchOverrides};
use crate::theme::{AppSettings, ThemeId, ThemeMode, ThemeStore, ThemeTokens};
use crate::views::welcome::open_shell_window;

actions!(
    und_app,
    [
        Quit,
        OpenNewWindow,
        OpenFolder,
        OpenSearch,
        CloseOverlay,
        ZoomIn,
        ZoomOut,
        ZoomFit,
        TabMap,
        TabStory,
        TabQuiz,
        TabChanges,
        ChooseAgent,
        OpenSettings,
    ]
);

#[derive(Debug, Default)]
struct LaunchArgs {
    project_path: Option<PathBuf>,
    open_themes: bool,
    theme_override: Option<ThemeId>,
    overrides: LaunchOverrides,
    #[cfg(feature = "qa-capture")]
    qa_capture_out: Option<PathBuf>,
    #[cfg(feature = "qa-capture")]
    qa_spike: bool,
}

fn parse_theme_arg(value: &str) -> Option<ThemeId> {
    match value.trim().to_ascii_lowercase().as_str() {
        "alpine-milk" | "alpine_milk" => Some(ThemeId::AlpineMilk),
        "buttercream-diner" | "buttercream_diner" => Some(ThemeId::ButtercreamDiner),
        "coastal-linen" | "coastal_linen" | "light" => Some(ThemeId::CoastalLinen),
        "sonoran-dusk" | "sonoran_dusk" => Some(ThemeId::SonoranDusk),
        "static-noir" | "static_noir" | "dark" => Some(ThemeId::StaticNoir),
        "velvet-dusk" | "velvet_dusk" => Some(ThemeId::VelvetDusk),
        _ => None,
    }
}

fn parse_launch_args() -> LaunchArgs {
    let mut parsed = LaunchArgs::default();
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--themes" => parsed.open_themes = true,
            "--theme" => {
                if let Some(val) = args.next() {
                    parsed.theme_override = parse_theme_arg(&val);
                }
            }
            "--tab" => {
                if let Some(val) = args.next() {
                    parsed.overrides.initial_tab = ActiveTab::from_cli_arg(&val);
                }
            }
            "--view" => {
                parsed.overrides.initial_view = args.next();
            }
            "--select" => {
                parsed.overrides.initial_select = args.next();
            }
            #[cfg(feature = "qa-capture")]
            "--qa-capture" => {
                parsed.qa_capture_out = args.next().map(PathBuf::from);
            }
            #[cfg(feature = "qa-capture")]
            "--qa-spike" => {
                parsed.qa_spike = true;
            }
            other if !other.starts_with("--") && parsed.project_path.is_none() => {
                parsed.project_path = Some(PathBuf::from(other));
            }
            _ => {}
        }
    }
    if parsed.theme_override.is_none() {
        if let Ok(theme_env) = std::env::var("UND_THEME") {
            parsed.theme_override = parse_theme_arg(&theme_env);
        }
    }
    if parsed.overrides.initial_tab.is_none() {
        if let Ok(tab_env) = std::env::var("UND_INITIAL_TAB") {
            parsed.overrides.initial_tab = ActiveTab::from_cli_arg(&tab_env);
        }
    }
    parsed
}

fn register_menus(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("secondary-q", Quit, None),
        KeyBinding::new("secondary-n", OpenNewWindow, None),
        KeyBinding::new("secondary-o", OpenFolder, None),
        KeyBinding::new("secondary-k", OpenSearch, None),
        KeyBinding::new("secondary-,", OpenSettings, None),
        KeyBinding::new("secondary-shift-a", ChooseAgent, None),
        KeyBinding::new("escape", CloseOverlay, None),
        KeyBinding::new("secondary-=", ZoomIn, None),
        KeyBinding::new("secondary--", ZoomOut, None),
        KeyBinding::new("secondary-0", ZoomFit, None),
        KeyBinding::new("secondary-1", TabMap, None),
        KeyBinding::new("secondary-2", TabStory, None),
        KeyBinding::new("secondary-3", TabQuiz, None),
        KeyBinding::new("secondary-4", TabChanges, None),
    ]);
    cx.on_action(|_: &Quit, cx| cx.quit());
    cx.on_action(|_: &OpenNewWindow, cx| {
        let _ = open_shell_window(None, false, LaunchOverrides::default(), cx);
    });
    cx.set_menus(vec![
        Menu {
            name: "und".into(),
            items: vec![
                MenuItem::action("Settings…", OpenSettings),
                MenuItem::action("Choose Agent…", ChooseAgent),
                MenuItem::separator(),
                MenuItem::action("Quit und", Quit),
            ],
        },
        Menu {
            name: "File".into(),
            items: vec![
                MenuItem::action("New Window", OpenNewWindow),
                MenuItem::action("Open Folder…", OpenFolder),
            ],
        },
        Menu {
            name: "View".into(),
            items: vec![
                MenuItem::action("Map", TabMap),
                MenuItem::action("Story", TabStory),
                MenuItem::action("Quiz", TabQuiz),
                MenuItem::action("Changes", TabChanges),
                MenuItem::action("Find a File", OpenSearch),
                MenuItem::action("Zoom In", ZoomIn),
                MenuItem::action("Zoom Out", ZoomOut),
                MenuItem::action("Fit Map", ZoomFit),
            ],
        },
    ]);
}

fn main() {
    // Judge each project's map with the person's own key (`trust`).
    und_core::trust::use_person_settings();
    let args = parse_launch_args();
    #[cfg(feature = "qa-capture")]
    if let Some(out_dir) = args.qa_capture_out {
        qa::capture::run_cli(out_dir, args.qa_spike);
        return;
    }
    let glass = platform::detect_glass_support();
    let settings = AppSettings::load();
    sound::start(settings.sounds, settings.sound_loudness);

    Application::new()
        .with_assets(UndAssets)
        .run(move |cx: &mut App| {
            if let Err(err) = assets::load_bundled_fonts(cx) {
                eprintln!("und: could not register bundled fonts: {err}");
            }

            let initial_mode = ThemeMode::from_window_appearance(cx.window_appearance());
            let mut store = ThemeStore::new(settings, initial_mode, glass.uses_translucency());
            if let Some(ref override_id) = args.theme_override {
                if let Some(tokens) = ThemeTokens::builtin(override_id) {
                    store
                        .settings
                        .select_theme(override_id.clone(), tokens.mode);
                    store.active = tokens;
                }
            }
            cx.set_global(store);

            register_menus(cx);
            quit::stop_agents_on_quit(cx);
            updates::center::start(cx);
            cli_tool::start(cx);
            // `UND_NO_ACTIVATE=1`: open without taking the keyboard from the
            // app in front. For window captures made by a script.
            if std::env::var_os("UND_NO_ACTIVATE").is_none() {
                cx.activate(true);
            }

            if let Err(err) =
                open_shell_window(args.project_path, args.open_themes, args.overrides, cx)
            {
                eprintln!("und: failed to open window: {err}");
                cx.quit();
            }
        });
}
