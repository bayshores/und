//! The und desktop app.
//!
//! It shows the same map as `und serve`, in its own window instead of a
//! browser tab. For every project it opens, the app scans the folder,
//! starts the map server (`crates/server`) on this computer only, and
//! points a window at it. The first window lets the user pick a folder.

// On Windows, do not open a black terminal window next to the app.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use anyhow::{bail, Context, Result};
use tauri::menu::{Menu, MenuItemBuilder};
use tauri::{AppHandle, Emitter, Manager, WebviewUrl, WebviewWindowBuilder};
use tauri_plugin_dialog::DialogExt;
use und_core::{scan_with_progress, ScanOptions, ScanProgress};
use und_server::{ServeOptions, Server};

/// The name Tauri knows the welcome window by.
const WELCOME: &str = "welcome";
const OPEN_PROJECT: &str = "open-project";
/// How many folders the welcome window remembers.
const MAX_RECENT: usize = 5;

/// Counts project windows, so that each gets its own name.
static PROJECT_WINDOWS: AtomicUsize = AtomicUsize::new(0);

/// The file that remembers which folders were opened, newest first.
fn recent_file(app: &AppHandle) -> Option<PathBuf> {
    app.path()
        .app_config_dir()
        .ok()
        .map(|folder| folder.join("recent.json"))
}

fn read_recent(app: &AppHandle) -> Vec<String> {
    recent_file(app)
        .and_then(|file| std::fs::read_to_string(file).ok())
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

/// Put `folder` at the top of the remembered folders. Forgetting is
/// harmless, so a failure to write is ignored.
fn remember(app: &AppHandle, folder: &Path) {
    let Some(file) = recent_file(app) else { return };
    let folder = folder.to_string_lossy().into_owned();
    let mut folders = read_recent(app);
    folders.retain(|known| *known != folder);
    folders.insert(0, folder);
    folders.truncate(MAX_RECENT);
    if let Some(parent) = file.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Ok(text) = serde_json::to_string_pretty(&folders) {
        let _ = std::fs::write(file, text);
    }
}

/// The folders opened before that still exist.
#[tauri::command]
fn recent_projects(app: AppHandle) -> Vec<String> {
    read_recent(&app)
        .into_iter()
        .filter(|folder| Path::new(folder).is_dir())
        .collect()
}

/// Show the system's "choose a folder" window. `None` if the user cancels.
#[tauri::command]
async fn choose_folder(app: AppHandle) -> Option<String> {
    app.dialog()
        .file()
        .set_title("Choose a project folder")
        .blocking_pick_folder()
        .and_then(|picked| picked.into_path().ok())
        .map(|folder| folder.to_string_lossy().into_owned())
}

/// Scan `folder` and show its map in a new window. The error text is
/// shown to the user as it is.
#[tauri::command]
async fn open_project(app: AppHandle, folder: String) -> Result<(), String> {
    open(&app, Path::new(&folder)).map_err(|problem| format!("{problem:#}"))
}

fn open(app: &AppHandle, folder: &Path) -> Result<()> {
    let root = folder
        .canonicalize()
        .with_context(|| format!("the folder {} does not exist", folder.display()))?;
    if !root.is_dir() {
        bail!(
            "{} is a file. Choose the folder of a project.",
            root.display()
        );
    }

    // A scan only re-reads changed files, so opening a project a second
    // time is fast. The welcome window shows how far it has come.
    let report = scan_with_progress(
        &ScanOptions {
            root: root.clone(),
            db_path: None,
            force: false,
        },
        &|progress: ScanProgress| {
            let _ = app.emit_to(WELCOME, "scan-progress", progress);
        },
    )?;
    let server = Server::bind(ServeOptions {
        root: root.clone(),
        db_path: report.db_path,
        port: None,
    })?;
    let url = server.url();
    // The server answers the window's requests until the app quits.
    std::thread::spawn(move || {
        if let Err(problem) = server.run() {
            eprintln!("und: the map server stopped: {problem:#}");
        }
    });

    let name = root
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "Project".to_string());
    let label = format!(
        "project-{}",
        PROJECT_WINDOWS.fetch_add(1, Ordering::Relaxed)
    );
    let address = url.parse().context("the map server gave a bad address")?;
    WebviewWindowBuilder::new(app, label, WebviewUrl::External(address))
        .title(format!("{name} | und"))
        .inner_size(1280.0, 820.0)
        .min_inner_size(760.0, 480.0)
        .build()
        .context("could not open a window")?;

    remember(app, &root);
    // The map is on screen now, so the welcome window has done its job.
    if let Some(welcome) = app.get_webview_window(WELCOME) {
        let _ = welcome.close();
    }
    Ok(())
}

/// Show the window that asks for a project folder, or bring it to the
/// front if it is open already.
fn show_welcome(app: &AppHandle) -> tauri::Result<()> {
    if let Some(window) = app.get_webview_window(WELCOME) {
        return window.set_focus();
    }
    WebviewWindowBuilder::new(app, WELCOME, WebviewUrl::App("index.html".into()))
        .title("und")
        .inner_size(520.0, 580.0)
        .resizable(false)
        .build()?;
    Ok(())
}

/// The standard menus, with "Open Project…" added to the File menu.
fn build_menu(app: &AppHandle) -> tauri::Result<Menu<tauri::Wry>> {
    let menu = Menu::default(app)?;
    let open_item = MenuItemBuilder::with_id(OPEN_PROJECT, "Open Project…")
        .accelerator("CmdOrCtrl+O")
        .build(app)?;
    for item in menu.items()? {
        if let Some(submenu) = item.as_submenu() {
            if submenu.text()? == "File" {
                submenu.prepend(&open_item)?;
            }
        }
    }
    Ok(menu)
}

fn main() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .invoke_handler(tauri::generate_handler![
            recent_projects,
            choose_folder,
            open_project
        ])
        .setup(|app| {
            let handle = app.handle().clone();
            app.set_menu(build_menu(&handle)?)?;
            app.on_menu_event(|app, event| {
                if event.id() == OPEN_PROJECT {
                    let _ = show_welcome(app);
                }
            });

            // `und-app <folder>` opens that folder right away.
            let folder = std::env::args()
                .nth(1)
                .filter(|argument| !argument.starts_with('-'));
            match folder {
                Some(folder) => {
                    // Scanning can take seconds: do it off the main thread,
                    // which must stay free to draw windows.
                    std::thread::spawn(move || {
                        if let Err(problem) = open(&handle, Path::new(&folder)) {
                            eprintln!("und: {problem:#}");
                            let _ = show_welcome(&handle);
                        }
                    });
                }
                None => show_welcome(&handle)?,
            }
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("the und app could not start");
}
