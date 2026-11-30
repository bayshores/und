//! Entry point for the cross-platform `und` GPUI desktop application.
//!
//! Boots GPUI with embedded `UndAssets`, registers bundled IBM Plex Sans and
//! IBM Plex Mono fonts, initializes persisted theme settings synchronized with
//! the OS appearance, and opens either the Welcome window or a scanned project
//! shell if a folder path argument is passed.

mod assets;
mod canvas;
mod platform;
mod theme;
mod theme_import;
mod views;

use std::path::PathBuf;

use gpui::{actions, App, Application, KeyBinding, Menu, MenuItem};

use crate::assets::UndAssets;
use crate::theme::{AppSettings, ThemeMode, ThemeStore};
use crate::views::welcome::open_shell_window;

actions!(und_app, [Quit, OpenNewWindow]);

#[derive(Debug, Default)]
struct LaunchArgs {
    project_path: Option<PathBuf>,
    open_themes: bool,
}

fn parse_launch_args() -> LaunchArgs {
    let mut parsed = LaunchArgs::default();
    for arg in std::env::args_os().skip(1) {
        if arg == "--themes" {
            parsed.open_themes = true;
            continue;
        }
        if parsed.project_path.is_none() {
            parsed.project_path = Some(PathBuf::from(arg));
        }
    }
    parsed
}

fn register_menus(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("secondary-q", Quit, None),
        KeyBinding::new("secondary-n", OpenNewWindow, None),
    ]);
    cx.on_action(|_: &Quit, cx| cx.quit());
    cx.on_action(|_: &OpenNewWindow, cx| {
        let _ = open_shell_window(None, false, cx);
    });
    cx.set_menus(vec![
        Menu {
            name: "und".into(),
            items: vec![MenuItem::action("Quit und", Quit)],
        },
        Menu {
            name: "File".into(),
            items: vec![MenuItem::action("New Window", OpenNewWindow)],
        },
    ]);
}

fn main() {
    let args = parse_launch_args();
    let glass = platform::detect_glass_support();
    let settings = AppSettings::load();

    Application::new()
        .with_assets(UndAssets)
        .run(move |cx: &mut App| {
            if let Err(err) = assets::load_bundled_fonts(cx) {
                eprintln!("und: could not register bundled IBM Plex fonts: {err}");
            }

            let initial_mode = ThemeMode::from_window_appearance(cx.window_appearance());
            let mut store = ThemeStore::new(settings, initial_mode, glass.uses_translucency());
            if let Ok(theme_env) = std::env::var("UND_THEME") {
                match theme_env.to_ascii_lowercase().as_str() {
                    "static_noir" | "dark" => {
                        store.settings.mode_override = Some(ThemeMode::Dark);
                        store.settings.dark_theme = crate::theme::ThemeId::StaticNoir;
                        store.active = crate::theme::ThemeTokens::static_noir();
                    }
                    "coastal_linen" | "light" => {
                        store.settings.mode_override = Some(ThemeMode::Light);
                        store.settings.light_theme = crate::theme::ThemeId::CoastalLinen;
                        store.active = crate::theme::ThemeTokens::coastal_linen();
                    }
                    _ => {}
                }
            }
            cx.set_global(store);

            register_menus(cx);
            cx.activate(true);

            if let Err(err) = open_shell_window(args.project_path, args.open_themes, cx) {
                eprintln!("und: failed to open window: {err}");
                cx.quit();
            }
        });
}
