//! Cross-platform OS integration: window chrome, runtime glass / Reduce
//! Transparency detection on macOS, custom titlebar configuration on Linux and
//! Windows, and smart external editor launching (`cursor`, `zed`, `code`, or OS default).

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};

use anyhow::{Context, Result};
use gpui::{
    point, px, App, Pixels, Size, TitlebarOptions, WindowBackgroundAppearance, WindowBounds,
    WindowDecorations, WindowOptions,
};

use crate::theme::EditorPreference;

/// Backing surface material selected for the current OS and accessibility settings.
// Only macOS makes the first two. On Linux and Windows they are unused,
// and CI turns that warning into an error.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GlassSupport {
    /// macOS with `NSGlassEffectView` available and Reduce Transparency off.
    LiquidGlass,
    /// macOS with `NSVisualEffectView` fallback and Reduce Transparency off.
    VisualEffect,
    /// Opaque themed surface (Reduce Transparency on, or Linux / Windows default).
    Opaque,
}

impl GlassSupport {
    pub fn uses_translucency(self) -> bool {
        matches!(self, Self::LiquidGlass | Self::VisualEffect)
    }
}

#[cfg(target_os = "macos")]
mod macos {
    use objc2::msg_send;
    use objc2::runtime::{AnyClass, AnyObject};

    /// Reads macOS Accessibility -> Display -> Reduce Transparency at runtime.
    pub fn reduce_transparency_enabled() -> bool {
        let Some(workspace_cls) = AnyClass::get(c"NSWorkspace") else {
            return false;
        };
        // SAFETY: `NSWorkspace.sharedWorkspace` and
        // `accessibilityDisplayShouldReduceTransparency` are standard AppKit selectors
        // returning an object pointer and a `BOOL`.
        unsafe {
            let shared: *mut AnyObject = msg_send![workspace_cls, sharedWorkspace];
            if shared.is_null() {
                return false;
            }
            let reduced: bool = msg_send![shared, accessibilityDisplayShouldReduceTransparency];
            reduced
        }
    }

    /// Reads macOS Accessibility -> Motion -> Reduce Motion at runtime.
    pub fn reduce_motion_enabled() -> bool {
        let Some(workspace_cls) = AnyClass::get(c"NSWorkspace") else {
            return false;
        };
        // SAFETY: `NSWorkspace.sharedWorkspace` and
        // `accessibilityDisplayShouldReduceMotion` are standard AppKit selectors
        // returning an object pointer and a `BOOL`.
        unsafe {
            let shared: *mut AnyObject = msg_send![workspace_cls, sharedWorkspace];
            if shared.is_null() {
                return false;
            }
            let reduced: bool = msg_send![shared, accessibilityDisplayShouldReduceMotion];
            reduced
        }
    }

    /// Checks whether macOS Liquid Glass (`NSGlassEffectView`) is present in AppKit.
    pub fn has_liquid_glass_class() -> bool {
        AnyClass::get(c"NSGlassEffectView").is_some()
    }

    /// Checks whether standard AppKit vibrancy (`NSVisualEffectView`) is present.
    pub fn has_visual_effect_class() -> bool {
        AnyClass::get(c"NSVisualEffectView").is_some()
    }
}

/// The app's own "Less motion" switch, in the Themes panel.
static LESS_MOTION: AtomicBool = AtomicBool::new(false);

/// Sets the app's own "Less motion" switch. It is kept in the settings
/// file (`AppSettings::less_motion`); this is the copy every screen reads.
pub fn set_less_motion(on: bool) {
    LESS_MOTION.store(on, Ordering::Relaxed);
}

/// `true` when views must change at once and nothing may move by itself:
/// the app's own switch is on, or the computer was asked for less motion.
pub fn reduce_motion_enabled() -> bool {
    LESS_MOTION.load(Ordering::Relaxed) || system_reduce_motion()
}

/// `true` when the person asked their computer for less motion on screen.
/// Read from the macOS setting; other systems answer `false` for now.
pub fn system_reduce_motion() -> bool {
    #[cfg(target_os = "macos")]
    {
        macos::reduce_motion_enabled()
    }
    #[cfg(not(target_os = "macos"))]
    {
        false
    }
}

/// Detects the best supported window surface material for the running OS.
pub fn detect_glass_support() -> GlassSupport {
    #[cfg(target_os = "macos")]
    {
        if macos::reduce_transparency_enabled() {
            return GlassSupport::Opaque;
        }
        if macos::has_liquid_glass_class() {
            return GlassSupport::LiquidGlass;
        }
        if macos::has_visual_effect_class() {
            return GlassSupport::VisualEffect;
        }
        GlassSupport::Opaque
    }
    #[cfg(not(target_os = "macos"))]
    {
        GlassSupport::Opaque
    }
}

/// Returns `true` when the app should draw right-aligned minimize / maximize / close
/// window buttons in the custom titlebar (Linux and Windows). macOS uses native traffic lights.
pub const fn uses_custom_window_controls() -> bool {
    !cfg!(target_os = "macos")
}

/// Width reserved on the left side of the titlebar for macOS native traffic lights.
pub fn leading_titlebar_inset() -> Pixels {
    if cfg!(target_os = "macos") {
        px(88.0)
    } else {
        px(16.0)
    }
}

/// Builds cross-platform GPUI `WindowOptions` honoring macOS overlay titlebars,
/// Reduce Transparency, and client-side themed titlebar chrome on Linux and Windows.
pub fn window_options(
    title: impl Into<gpui::SharedString>,
    size: Size<Pixels>,
    min_size: Size<Pixels>,
    glass: GlassSupport,
    cx: &App,
) -> WindowOptions {
    let title = title.into();
    let window_background = if glass.uses_translucency() {
        WindowBackgroundAppearance::Blurred
    } else {
        WindowBackgroundAppearance::Opaque
    };

    #[cfg(target_os = "macos")]
    let titlebar = Some(TitlebarOptions {
        title: Some(title),
        appears_transparent: true,
        traffic_light_position: Some(point(px(16.0), px(19.0))),
    });

    #[cfg(not(target_os = "macos"))]
    let titlebar = Some(TitlebarOptions {
        title: Some(title),
        appears_transparent: true,
        traffic_light_position: None,
    });

    #[cfg(any(target_os = "linux", target_os = "freebsd"))]
    let window_decorations = Some(WindowDecorations::Client);
    #[cfg(not(any(target_os = "linux", target_os = "freebsd")))]
    let window_decorations: Option<WindowDecorations> = None;

    // Ensure `point` and `WindowDecorations` stay referenced cleanly across targets.
    let _ = (point::<Pixels>, WindowDecorations::Client);

    WindowOptions {
        window_bounds: Some(WindowBounds::centered(size, cx)),
        titlebar,
        window_background,
        window_decorations,
        window_min_size: Some(min_size),
        app_id: Some("dev.bayshores.und".to_string()),
        ..WindowOptions::default()
    }
}

/// Concrete command specification for launching an external editor or OS opener.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EditorCommand {
    pub program: String,
    pub args: Vec<String>,
    pub editor_label: &'static str,
}

/// Available editor binaries discovered on the current machine.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DetectedEditors {
    pub cursor: Option<PathBuf>,
    pub zed: Option<PathBuf>,
    pub code: Option<PathBuf>,
}

impl DetectedEditors {
    /// Probes `$PATH` and standard install folders for `cursor`, `zed`, and `code`.
    pub fn detect() -> Self {
        Self {
            cursor: find_editor_binary("cursor", cursor_fallback_paths()),
            zed: find_editor_binary("zed", zed_fallback_paths()),
            code: find_editor_binary("code", vscode_fallback_paths()),
        }
    }
}

/// Resolves the command line to open `path` (optionally at 1-based `line`) for `pref`.
pub fn build_editor_command(
    path: &Path,
    line: Option<u32>,
    pref: EditorPreference,
    detected: &DetectedEditors,
) -> EditorCommand {
    let target_with_line = match line {
        Some(n) if n > 0 => format!("{}:{n}", path.display()),
        _ => path.display().to_string(),
    };
    let plain_path = path.display().to_string();

    let pick_cursor = || {
        detected.cursor.as_ref().map(|bin| EditorCommand {
            program: bin.display().to_string(),
            args: vec!["--goto".to_string(), target_with_line.clone()],
            editor_label: "Cursor",
        })
    };
    let pick_zed = || {
        detected.zed.as_ref().map(|bin| EditorCommand {
            program: bin.display().to_string(),
            args: vec![target_with_line.clone()],
            editor_label: "Zed",
        })
    };
    let pick_vscode = || {
        detected.code.as_ref().map(|bin| EditorCommand {
            program: bin.display().to_string(),
            args: vec!["--goto".to_string(), target_with_line.clone()],
            editor_label: "VS Code",
        })
    };

    let selected = match pref {
        EditorPreference::Auto => pick_cursor().or_else(pick_zed).or_else(pick_vscode),
        EditorPreference::Cursor => pick_cursor(),
        EditorPreference::Zed => pick_zed(),
        EditorPreference::VsCode => pick_vscode(),
        EditorPreference::SystemDefault => None,
    };

    selected.unwrap_or_else(|| os_default_open_command(&plain_path))
}

/// Opens `path` at `line` in the user's chosen or auto-detected editor, falling back
/// to the OS default opener (`open` on macOS, `xdg-open` on Linux, `cmd /C start` on Windows).
pub fn open_in_editor(
    path: &Path,
    line: Option<u32>,
    pref: EditorPreference,
) -> Result<EditorCommand> {
    let detected = DetectedEditors::detect();
    let cmd = build_editor_command(path, line, pref, &detected);
    Command::new(&cmd.program)
        .args(&cmd.args)
        .spawn()
        .with_context(|| format!("could not launch {} ({})", cmd.editor_label, cmd.program))?;
    Ok(cmd)
}

fn os_default_open_command(path: &str) -> EditorCommand {
    #[cfg(target_os = "macos")]
    {
        EditorCommand {
            program: "open".to_string(),
            args: vec![path.to_string()],
            editor_label: "System Default",
        }
    }
    #[cfg(target_os = "windows")]
    {
        EditorCommand {
            program: "cmd".to_string(),
            args: vec![
                "/C".to_string(),
                "start".to_string(),
                String::new(),
                path.to_string(),
            ],
            editor_label: "System Default",
        }
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        EditorCommand {
            program: "xdg-open".to_string(),
            args: vec![path.to_string()],
            editor_label: "System Default",
        }
    }
}

fn find_editor_binary(name: &str, fallbacks: Vec<PathBuf>) -> Option<PathBuf> {
    if let Some(path_var) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path_var) {
            for candidate_name in binary_candidates(name) {
                let candidate = dir.join(candidate_name);
                if candidate.is_file() {
                    return Some(candidate);
                }
            }
        }
    }
    fallbacks.into_iter().find(|p| p.is_file())
}

fn binary_candidates(name: &str) -> Vec<String> {
    #[cfg(target_os = "windows")]
    {
        vec![
            format!("{name}.cmd"),
            format!("{name}.exe"),
            name.to_string(),
        ]
    }
    #[cfg(not(target_os = "windows"))]
    {
        vec![name.to_string()]
    }
}

fn cursor_fallback_paths() -> Vec<PathBuf> {
    #[cfg(target_os = "macos")]
    {
        vec![
            PathBuf::from("/Applications/Cursor.app/Contents/Resources/app/bin/cursor"),
            PathBuf::from("/usr/local/bin/cursor"),
        ]
    }
    #[cfg(target_os = "windows")]
    {
        std::env::var_os("LOCALAPPDATA")
            .map(|local| {
                vec![PathBuf::from(local).join("Programs/cursor/resources/app/bin/cursor.cmd")]
            })
            .unwrap_or_default()
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        vec![
            PathBuf::from("/usr/local/bin/cursor"),
            PathBuf::from("/usr/bin/cursor"),
        ]
    }
}

fn zed_fallback_paths() -> Vec<PathBuf> {
    #[cfg(target_os = "macos")]
    {
        vec![
            PathBuf::from("/Applications/Zed.app/Contents/MacOS/cli"),
            PathBuf::from("/opt/homebrew/bin/zed"),
            PathBuf::from("/usr/local/bin/zed"),
        ]
    }
    #[cfg(target_os = "windows")]
    {
        std::env::var_os("LOCALAPPDATA")
            .map(|local| vec![PathBuf::from(local).join("Programs/Zed/zed.exe")])
            .unwrap_or_default()
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        vec![
            PathBuf::from("/usr/local/bin/zed"),
            PathBuf::from("/usr/bin/zed"),
        ]
    }
}

fn vscode_fallback_paths() -> Vec<PathBuf> {
    #[cfg(target_os = "macos")]
    {
        vec![
            PathBuf::from("/Applications/Visual Studio Code.app/Contents/Resources/app/bin/code"),
            PathBuf::from("/usr/local/bin/code"),
        ]
    }
    #[cfg(target_os = "windows")]
    {
        std::env::var_os("LOCALAPPDATA")
            .map(|local| vec![PathBuf::from(local).join("Programs/Microsoft VS Code/bin/code.cmd")])
            .unwrap_or_default()
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        vec![
            PathBuf::from("/usr/local/bin/code"),
            PathBuf::from("/usr/bin/code"),
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn auto_detect_prefers_cursor_then_zed_then_vscode_then_os_default() {
        let file = Path::new("/tmp/project/src/main.rs");

        let all = DetectedEditors {
            cursor: Some(PathBuf::from("/bin/cursor")),
            zed: Some(PathBuf::from("/bin/zed")),
            code: Some(PathBuf::from("/bin/code")),
        };
        let cmd = build_editor_command(file, Some(42), EditorPreference::Auto, &all);
        assert_eq!(cmd.program, "/bin/cursor");
        assert_eq!(cmd.args, vec!["--goto", "/tmp/project/src/main.rs:42"]);

        let zed_only = DetectedEditors {
            cursor: None,
            zed: Some(PathBuf::from("/bin/zed")),
            code: Some(PathBuf::from("/bin/code")),
        };
        let cmd = build_editor_command(file, Some(14), EditorPreference::Auto, &zed_only);
        assert_eq!(cmd.program, "/bin/zed");
        assert_eq!(cmd.args, vec!["/tmp/project/src/main.rs:14"]);

        let code_only = DetectedEditors {
            cursor: None,
            zed: None,
            code: Some(PathBuf::from("/bin/code")),
        };
        let cmd = build_editor_command(file, Some(7), EditorPreference::Auto, &code_only);
        assert_eq!(cmd.program, "/bin/code");
        assert_eq!(cmd.args, vec!["--goto", "/tmp/project/src/main.rs:7"]);

        let none = DetectedEditors::default();
        let cmd = build_editor_command(file, Some(7), EditorPreference::Auto, &none);
        assert_eq!(cmd.editor_label, "System Default");
    }

    #[test]
    fn explicit_editor_preference_honored() {
        let file = Path::new("/tmp/project/ui/App.tsx");
        let all = DetectedEditors {
            cursor: Some(PathBuf::from("/bin/cursor")),
            zed: Some(PathBuf::from("/bin/zed")),
            code: Some(PathBuf::from("/bin/code")),
        };

        let zed = build_editor_command(file, Some(19), EditorPreference::Zed, &all);
        assert_eq!(zed.program, "/bin/zed");
        assert_eq!(zed.args, vec!["/tmp/project/ui/App.tsx:19"]);

        let code = build_editor_command(file, None, EditorPreference::VsCode, &all);
        assert_eq!(code.program, "/bin/code");
        assert_eq!(code.args, vec!["--goto", "/tmp/project/ui/App.tsx"]);

        let system = build_editor_command(file, Some(5), EditorPreference::SystemDefault, &all);
        assert_eq!(system.editor_label, "System Default");
    }

    #[test]
    fn glass_detection_runs_without_panicking() {
        let support = detect_glass_support();
        #[cfg(not(target_os = "macos"))]
        assert_eq!(support, GlassSupport::Opaque);
        #[cfg(target_os = "macos")]
        let _ = support;
    }
}
