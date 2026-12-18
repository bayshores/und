//! Cross-platform OS integration: window chrome, runtime glass / Reduce
//! Transparency detection on macOS, custom titlebar configuration on Linux and
//! Windows, and smart external editor launching (`cursor`, `zed`, `code`, or OS default).

use std::path::{Path, PathBuf};
use std::process::Command;
#[cfg(not(test))]
use std::sync::atomic::{AtomicBool, Ordering};

use anyhow::{Context, Result};
use gpui::{
    point, px, App, Pixels, Size, TitlebarOptions, WindowBackgroundAppearance, WindowBounds,
    WindowDecorations, WindowOptions,
};

use crate::theme::EditorPreference;

/// Backing surface material selected for the current OS and accessibility settings.
// Only macOS makes the first two, and only Windows makes the third. On
// the other systems they are unused, and CI turns that warning into an
// error.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GlassSupport {
    /// macOS with `NSGlassEffectView` available and Reduce Transparency off.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    LiquidGlass,
    /// macOS with `NSVisualEffectView` fallback and Reduce Transparency off.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    VisualEffect,
    /// Windows 11 with "Transparency effects" on: the blur behind the
    /// window that Windows calls acrylic. GPUI 0.2.2 has no Mica.
    #[cfg_attr(not(any(target_os = "windows", test)), allow(dead_code))]
    Acrylic,
    /// Opaque themed surface (the person asked for less transparency, or
    /// Windows 10, or Linux).
    Opaque,
}

impl GlassSupport {
    pub fn uses_translucency(self) -> bool {
        matches!(self, Self::LiquidGlass | Self::VisualEffect | Self::Acrylic)
    }
}

/// The first build of Windows 11. Windows 10 stays below it.
#[cfg(any(target_os = "windows", test))]
const WINDOWS_11_BUILD: u32 = 22_000;

/// What the window is made of on Windows. `build` is the build number
/// of Windows, `None` when Windows did not say. `transparency_effects`
/// is the switch in Settings, Personalization, Colors.
///
/// Windows 10 can blur too, but moving a blurred window is slow there,
/// so it keeps the opaque window.
#[cfg(any(target_os = "windows", test))]
fn windows_glass_support(build: Option<u32>, transparency_effects: bool) -> GlassSupport {
    match build {
        Some(build) if build >= WINDOWS_11_BUILD && transparency_effects => GlassSupport::Acrylic,
        _ => GlassSupport::Opaque,
    }
}

#[cfg(target_os = "windows")]
mod windows {
    use std::ffi::c_void;

    /// `RTL_OSVERSIONINFOW` of the Windows API. Windows fills all of it,
    /// and only the build number is read here.
    #[allow(dead_code)]
    #[repr(C)]
    struct OsVersionInfo {
        size: u32,
        major: u32,
        minor: u32,
        build: u32,
        platform_id: u32,
        service_pack: [u16; 128],
    }

    #[link(name = "ntdll")]
    extern "system" {
        fn RtlGetVersion(info: *mut OsVersionInfo) -> i32;
    }

    #[link(name = "advapi32")]
    extern "system" {
        fn RegGetValueW(
            key: isize,
            sub_key: *const u16,
            value: *const u16,
            flags: u32,
            kind: *mut u32,
            data: *mut c_void,
            size: *mut u32,
        ) -> i32;
    }

    /// `HKEY_CURRENT_USER`: the settings of the person who is signed in.
    const HKEY_CURRENT_USER: isize = 0x8000_0001_u32 as i32 as isize;
    /// `RRF_RT_REG_DWORD`: only read the value when it is a 32-bit number.
    const ONLY_A_NUMBER: u32 = 0x10;

    /// The build number of Windows, like 22631 for Windows 11 23H2.
    pub fn build_number() -> Option<u32> {
        let mut info = OsVersionInfo {
            size: std::mem::size_of::<OsVersionInfo>() as u32,
            major: 0,
            minor: 0,
            build: 0,
            platform_id: 0,
            service_pack: [0; 128],
        };
        // SAFETY: `RtlGetVersion` fills the structure it is given. `info`
        // has the layout and the size the call expects, and lives until
        // the call returns.
        let status = unsafe { RtlGetVersion(&mut info) };
        (status == 0).then_some(info.build)
    }

    /// The switch "Transparency effects" in Settings, Personalization,
    /// Colors. Windows has it on until the person turns it off, so a
    /// value that cannot be read counts as on.
    pub fn transparency_effects_on() -> bool {
        let wide = |text: &str| -> Vec<u16> { text.encode_utf16().chain(Some(0)).collect() };
        let sub_key = wide(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize");
        let value = wide("EnableTransparency");
        let mut number: u32 = 1;
        let mut size = std::mem::size_of::<u32>() as u32;
        // SAFETY: both names end in a zero, and `number` and `size`
        // describe a buffer of 4 bytes, which is what a 32-bit number
        // needs. All of them live until the call returns.
        let status = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                sub_key.as_ptr(),
                value.as_ptr(),
                ONLY_A_NUMBER,
                std::ptr::null_mut(),
                (&mut number as *mut u32).cast::<c_void>(),
                &mut size,
            )
        };
        status != 0 || number != 0
    }
}

#[cfg(target_os = "macos")]
mod macos {
    use block2::RcBlock;
    use objc2::msg_send;
    use objc2::rc::Retained;
    use objc2::runtime::{AnyClass, AnyObject};

    /// The listener for pinches that `watch_pinch` started. Dropping it
    /// stops the listener.
    pub struct PinchWatch {
        monitor: Retained<AnyObject>,
    }

    impl Drop for PinchWatch {
        fn drop(&mut self) {
            let Some(event_cls) = AnyClass::get(c"NSEvent") else {
                return;
            };
            // SAFETY: `+[NSEvent removeMonitor:]` takes the object that
            // `addLocalMonitorForEventsMatchingMask:handler:` returned,
            // and that is what `monitor` holds.
            unsafe {
                let _: () = msg_send![event_cls, removeMonitor: &*self.monitor];
            }
        }
    }

    /// Asks macOS for the pinches made on a trackpad over one of the
    /// app's windows. GPUI 0.2.2 does not pass them on: macOS sends a
    /// pinch as a "magnify" event, and GPUI's window has no method for
    /// it. So the app listens for the event itself, with a monitor for
    /// its own events. The event goes on unchanged.
    ///
    /// `on_pinch` gets how much nearer the fingers ask the picture to
    /// come: 0.1 is 10% nearer, a negative number is farther away. It is
    /// called on the main thread, while macOS hands out the event.
    pub fn watch_pinch(on_pinch: impl Fn(f32) + 'static) -> Option<PinchWatch> {
        /// `NSEventMaskMagnify`.
        const MAGNIFY: u64 = 1 << 30;
        let event_cls = AnyClass::get(c"NSEvent")?;
        let handler = RcBlock::new(move |event: *mut AnyObject| -> *mut AnyObject {
            if !event.is_null() {
                // SAFETY: the monitor only gets magnify events, and
                // `-[NSEvent magnification]` returns a `CGFloat`, which is
                // an `f64` on every Mac this app runs on.
                let by: f64 = unsafe { msg_send![event, magnification] };
                on_pinch(by as f32);
            }
            event
        });
        // SAFETY: `+[NSEvent addLocalMonitorForEventsMatchingMask:handler:]`
        // takes an event mask (an unsigned 64-bit number) and a block that
        // gets an `NSEvent` and returns one. AppKit copies the block. The
        // result is an object, or nil.
        let monitor: Option<Retained<AnyObject>> = unsafe {
            msg_send![
                event_cls,
                addLocalMonitorForEventsMatchingMask: MAGNIFY,
                handler: &*handler
            ]
        };
        monitor.map(|monitor| PinchWatch { monitor })
    }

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

#[cfg(target_os = "macos")]
pub use macos::{watch_pinch, PinchWatch};

/// The listener for pinches. Only the Mac has one: see `watch_pinch` in
/// the `macos` part of this file.
#[cfg(not(target_os = "macos"))]
pub struct PinchWatch;

/// On Windows and Linux GPUI 0.2.2 gives the app no pinch, and there is
/// no way around it as on the Mac. Nothing is listened for.
#[cfg(not(target_os = "macos"))]
pub fn watch_pinch(_on_pinch: impl Fn(f32) + 'static) -> Option<PinchWatch> {
    None
}

/// The app's own "Less motion" switch, in the Themes panel.
#[cfg(not(test))]
static LESS_MOTION: AtomicBool = AtomicBool::new(false);

// In tests the switch is one per thread, as the test config folder and the
// heard sounds are: each test runs on its own thread (a GPUI test runs its
// window there too), so tests that set it run side by side without a lock.
#[cfg(test)]
thread_local! {
    static LESS_MOTION: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// No longer needed: the switch is one per test thread now. Kept, doing
/// nothing, only so that branches written before this change still build;
/// remove it once none of them calls it (issue #356).
#[cfg(test)]
#[allow(dead_code)]
pub fn motion_switch_lock() -> NoLock {
    NoLock
}

/// What `motion_switch_lock` gives: nothing to hold.
#[cfg(test)]
#[allow(dead_code)]
pub struct NoLock;

/// Sets the app's own "Less motion" switch. It is kept in the settings
/// file (`AppSettings::less_motion`); this is the copy every screen reads.
pub fn set_less_motion(on: bool) {
    #[cfg(not(test))]
    LESS_MOTION.store(on, Ordering::Relaxed);
    #[cfg(test)]
    LESS_MOTION.set(on);
}

/// `true` when views must change at once and nothing may move by itself:
/// the app's own switch is on, or the computer was asked for less motion.
pub fn reduce_motion_enabled() -> bool {
    #[cfg(not(test))]
    let app = LESS_MOTION.load(Ordering::Relaxed);
    #[cfg(test)]
    let app = LESS_MOTION.get();
    app || system_reduce_motion()
}

#[cfg(all(target_os = "macos", not(test)))]
static SYSTEM_REDUCE_MOTION_INIT: AtomicBool = AtomicBool::new(false);
#[cfg(all(target_os = "macos", not(test)))]
static SYSTEM_REDUCE_MOTION: AtomicBool = AtomicBool::new(false);

/// Re-reads the OS Reduce Motion accessibility setting into the cached atomic
/// so hot render/event paths avoid per-frame Objective-C calls. Call on window
/// activation to pick up live macOS System Settings changes.
///
/// In tests this stays `false` so headless macOS CI runners with Reduce Motion
/// enabled never perturb motion/animation tests (which toggle app-level
/// `set_less_motion` per thread instead).
#[allow(dead_code)]
pub fn refresh_system_reduce_motion() -> bool {
    #[cfg(all(target_os = "macos", not(test)))]
    {
        let value = macos::reduce_motion_enabled();
        SYSTEM_REDUCE_MOTION.store(value, Ordering::Relaxed);
        SYSTEM_REDUCE_MOTION_INIT.store(true, Ordering::Release);
        value
    }
    #[cfg(not(all(target_os = "macos", not(test))))]
    {
        false
    }
}

/// `true` when the person asked their computer for less motion on screen.
/// Read from the macOS setting (cached in an `AtomicBool`, initialized on
/// first call and refreshed via [`refresh_system_reduce_motion`]); other
/// systems (and unit tests) answer `false`.
pub fn system_reduce_motion() -> bool {
    #[cfg(all(target_os = "macos", not(test)))]
    {
        if !SYSTEM_REDUCE_MOTION_INIT.load(Ordering::Acquire) {
            return refresh_system_reduce_motion();
        }
        SYSTEM_REDUCE_MOTION.load(Ordering::Relaxed)
    }
    #[cfg(not(all(target_os = "macos", not(test))))]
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
    #[cfg(target_os = "windows")]
    {
        windows_glass_support(windows::build_number(), windows::transparency_effects_on())
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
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
    // `Blurred` is the only see-through window with a blur that GPUI
    // offers: vibrancy on macOS, acrylic on Windows.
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
    // A test must not start a program on the computer it runs on.
    if cfg!(test) {
        return Ok(cmd);
    }
    Command::new(&cmd.program)
        .args(&cmd.args)
        .spawn()
        .with_context(|| format!("couldn't start {} ({})", cmd.editor_label, cmd.program))?;
    Ok(cmd)
}

fn os_default_open_command(path: &str) -> EditorCommand {
    #[cfg(target_os = "macos")]
    {
        EditorCommand {
            program: "open".to_string(),
            args: vec![path.to_string()],
            editor_label: "your default app",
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
            editor_label: "your default app",
        }
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        EditorCommand {
            program: "xdg-open".to_string(),
            args: vec![path.to_string()],
            editor_label: "your default app",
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
    fn only_windows_11_with_transparency_effects_gets_a_see_through_window() {
        // Windows 11, from its first build on.
        assert_eq!(
            windows_glass_support(Some(22_000), true),
            GlassSupport::Acrylic
        );
        assert_eq!(
            windows_glass_support(Some(26_100), true),
            GlassSupport::Acrylic
        );
        assert!(GlassSupport::Acrylic.uses_translucency());
        // The person turned "Transparency effects" off.
        assert_eq!(
            windows_glass_support(Some(26_100), false),
            GlassSupport::Opaque
        );
        // Windows 10 stays as it is, and so does a Windows that does not
        // say which one it is.
        assert_eq!(
            windows_glass_support(Some(19_045), true),
            GlassSupport::Opaque
        );
        assert_eq!(windows_glass_support(None, true), GlassSupport::Opaque);
        assert!(!GlassSupport::Opaque.uses_translucency());
    }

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
        assert_eq!(cmd.editor_label, "your default app");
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
        assert_eq!(system.editor_label, "your default app");
    }

    #[test]
    fn glass_detection_runs_without_panicking() {
        let support = detect_glass_support();
        #[cfg(not(target_os = "macos"))]
        assert_eq!(support, GlassSupport::Opaque);
        #[cfg(target_os = "macos")]
        let _ = support;
    }

    #[test]
    fn system_reduce_motion_cache_matches_refresh() {
        #[cfg(target_os = "macos")]
        let _ = macos::reduce_motion_enabled();
        let refreshed = refresh_system_reduce_motion();
        assert_eq!(system_reduce_motion(), refreshed);
    }
}
