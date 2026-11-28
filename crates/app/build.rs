//! Runs before the app is compiled: Tauri reads `tauri.conf.json` and the
//! `capabilities` folder here and prepares the window settings and icons.

fn main() {
    tauri_build::build()
}
