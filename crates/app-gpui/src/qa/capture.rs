//! Layer 2: Opt-in offscreen full-window PNG capture (`--qa-capture <dir>` and
//! `#[ignore] fn qa_capture_all_screens`).
//!
//! Strictly obeys the no-desktop-control rule:
//! - On macOS, sets `NSApplicationActivationPolicyProhibited` and boots
//!   `gpui::Application::headless()` so no Dock icon or menu bar switch occurs.
//! - Opens `ShellWindow` with `WindowOptions { show: false, focus: false, .. }`
//!   so no window is ever ordered onto the screen or steals focus.
//! - Intercepts the `CAMetalDrawable` rendered by GPUI's `MetalRenderer` during
//!   offscreen `displayLayer:` with `framebufferOnly = NO`, reads back the
//!   `BGRA8Unorm` texture pixels via `MTLTexture::getBytes`, and saves real PNGs.
//! - Synthetic key/scroll events are delivered directly to the offscreen
//!   `NSView` in-process and are NEVER posted to the macOS HID/window server.

#[cfg(any(test, target_os = "macos"))]
use std::path::Path;
use std::path::PathBuf;

/// Runs the offscreen QA screenshot capture into `out_dir`.
///
/// Called from `main()` on the main thread when `--qa-capture <dir>` is passed.
#[cfg(target_os = "macos")]
pub fn run_cli(out_dir: PathBuf, spike_only: bool) {
    macos::run_offscreen_capture(out_dir, spike_only);
}

#[cfg(not(target_os = "macos"))]
pub fn run_cli(out_dir: PathBuf, _spike_only: bool) {
    eprintln!(
        "qa-capture: offscreen Metal capture is macOS-only (target dir: {}); \
         use `qa_writes_every_picture` for cross-platform SVG/PNG frames.",
        out_dir.display()
    );
}

/// Checks that a PNG exists, decodes cleanly, has non-zero dimensions,
/// and is not a blank uniform frame (non-zero luminance variance).
#[cfg(any(test, target_os = "macos"))]
pub fn verify_non_blank_png(path: &Path) -> Result<(u32, u32, f64), String> {
    let img = image::open(path)
        .map_err(|err| format!("failed to decode {}: {err}", path.display()))?
        .to_rgba8();
    let (w, h) = img.dimensions();
    if w == 0 || h == 0 {
        return Err(format!("{} has zero dimensions ({w}x{h})", path.display()));
    }
    let pixels = img.as_raw();
    let count = (w as usize * h as usize).max(1);
    let stride = (count / 8192).max(1);
    let mut sum = 0.0f64;
    let mut sum_sq = 0.0f64;
    let mut samples = 0usize;
    for idx in (0..count).step_by(stride) {
        let base = idx * 4;
        let luma = 0.2126 * f64::from(pixels[base])
            + 0.7152 * f64::from(pixels[base + 1])
            + 0.0722 * f64::from(pixels[base + 2]);
        sum += luma;
        sum_sq += luma * luma;
        samples += 1;
    }
    let mean = sum / samples as f64;
    let variance = (sum_sq / samples as f64 - mean * mean).max(0.0);
    if variance < 1.0 {
        return Err(format!(
            "{} appears blank/uniform (mean luma={mean:.2}, variance={variance:.3})",
            path.display()
        ));
    }
    Ok((w, h, variance))
}

#[cfg(target_os = "macos")]
mod macos {
    use std::cell::Cell;
    use std::ffi::c_void;
    use std::path::{Path, PathBuf};
    use std::ptr;
    use std::time::{Duration, Instant};

    use gpui::{
        point, px, size, App, AppContext, Application, BorrowAppContext, Bounds, WindowBounds,
    };
    use objc2::encode::{Encode, Encoding, RefEncode};
    use objc2::ffi::{self, objc_retain};
    use objc2::runtime::{AnyClass, AnyObject, Bool, Imp, Sel};
    use objc2::{msg_send, sel};

    use super::verify_non_blank_png;
    use crate::assets::UndAssets;
    use crate::state::LaunchOverrides;
    use crate::theme::{AppSettings, ThemeId, ThemeMode, ThemeStore, ThemeTokens};
    use crate::views::settings::SettingsSection;
    use crate::views::welcome::ShellWindow;
    use crate::{CloseOverlay, TabChanges, TabMap, TabQuiz, TabStory, ZoomFit};

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct MtlOrigin {
        x: usize,
        y: usize,
        z: usize,
    }

    unsafe impl Encode for MtlOrigin {
        const ENCODING: Encoding =
            Encoding::Struct("?", &[usize::ENCODING, usize::ENCODING, usize::ENCODING]);
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct MtlSize {
        width: usize,
        height: usize,
        depth: usize,
    }

    unsafe impl Encode for MtlSize {
        const ENCODING: Encoding =
            Encoding::Struct("?", &[usize::ENCODING, usize::ENCODING, usize::ENCODING]);
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct MtlRegion {
        origin: MtlOrigin,
        size: MtlSize,
    }

    unsafe impl Encode for MtlRegion {
        const ENCODING: Encoding = Encoding::Struct("?", &[MtlOrigin::ENCODING, MtlSize::ENCODING]);
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct CgPoint {
        x: f64,
        y: f64,
    }

    unsafe impl Encode for CgPoint {
        const ENCODING: Encoding = Encoding::Struct("CGPoint", &[f64::ENCODING, f64::ENCODING]);
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct CgSize {
        width: f64,
        height: f64,
    }

    unsafe impl Encode for CgSize {
        const ENCODING: Encoding = Encoding::Struct("CGSize", &[f64::ENCODING, f64::ENCODING]);
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct CgRect {
        origin: CgPoint,
        size: CgSize,
    }

    unsafe impl Encode for CgRect {
        const ENCODING: Encoding =
            Encoding::Struct("CGRect", &[CgPoint::ENCODING, CgSize::ENCODING]);
    }

    #[repr(C)]
    struct CgEventOpaque {
        _private: [u8; 0],
    }

    unsafe impl RefEncode for CgEventOpaque {
        const ENCODING_REF: Encoding = Encoding::Pointer(&Encoding::Struct("__CGEvent", &[]));
    }

    #[link(name = "CoreGraphics", kind = "framework")]
    extern "C" {
        fn CGEventCreateScrollWheelEvent(
            source: *const c_void,
            units: u32,
            wheel_count: u32,
            wheel1: i32,
            ...
        ) -> *mut CgEventOpaque;
        fn CGEventSetLocation(event: *mut CgEventOpaque, location: CgPoint);
        fn CFRelease(cf: *const c_void);
    }

    thread_local! {
        static CAPTURE_ARMED: Cell<bool> = const { Cell::new(false) };
        static LAST_DRAWABLE: Cell<*mut AnyObject> = const { Cell::new(ptr::null_mut()) };
    }

    static mut ORIG_NEXT_DRAWABLE: Option<Imp> = None;

    unsafe extern "C-unwind" fn hooked_next_drawable(
        this: *mut AnyObject,
        sel: Sel,
    ) -> *mut AnyObject {
        let orig = unsafe { ORIG_NEXT_DRAWABLE.expect("original nextDrawable IMP") };
        let orig_fn: unsafe extern "C-unwind" fn(*mut AnyObject, Sel) -> *mut AnyObject =
            unsafe { std::mem::transmute(orig) };
        let drawable = unsafe { orig_fn(this, sel) };
        if !drawable.is_null() && CAPTURE_ARMED.with(Cell::get) {
            let retained = unsafe { objc_retain(drawable.cast()).cast::<AnyObject>() };
            LAST_DRAWABLE.with(|slot| {
                let prev = slot.replace(retained);
                if !prev.is_null() {
                    let _: () = unsafe { msg_send![prev, release] };
                }
            });
        }
        drawable
    }

    fn install_metal_drawable_hook() {
        unsafe {
            let Some(cls) = AnyClass::get(c"CAMetalLayer") else {
                panic!("CAMetalLayer class not found");
            };
            let method = ffi::class_getInstanceMethod(cls, sel!(nextDrawable));
            assert!(
                !method.is_null(),
                "CAMetalLayer.nextDrawable method missing"
            );
            let new_imp: Imp = std::mem::transmute(
                hooked_next_drawable
                    as unsafe extern "C-unwind" fn(*mut AnyObject, Sel) -> *mut AnyObject,
            );
            let old_imp = ffi::method_setImplementation(method, new_imp)
                .expect("failed to swizzle CAMetalLayer.nextDrawable");
            ORIG_NEXT_DRAWABLE = Some(old_imp);
        }
    }

    /// Sets `NSApplicationActivationPolicyProhibited` (2) before GPUI boots so
    /// the process never gets a Dock icon, menu bar ownership, or window focus.
    fn prohibit_activation() {
        unsafe {
            if let Some(ns_app_cls) = AnyClass::get(c"NSApplication") {
                let app: *mut AnyObject = msg_send![ns_app_cls, sharedApplication];
                if !app.is_null() {
                    let _: Bool = msg_send![app, setActivationPolicy: 2isize];
                }
            }
        }
    }

    /// Finds the single offscreen `NSWindow`, its Metal-backed `NSView`, and `CAMetalLayer`.
    fn find_window_view_layer() -> Option<(*mut AnyObject, *mut AnyObject, *mut AnyObject)> {
        unsafe {
            let ns_app_cls = AnyClass::get(c"NSApplication")?;
            let app: *mut AnyObject = msg_send![ns_app_cls, sharedApplication];
            let windows: *mut AnyObject = msg_send![app, windows];
            let count: usize = msg_send![windows, count];
            for idx in (0..count).rev() {
                let win: *mut AnyObject = msg_send![windows, objectAtIndex: idx];
                let content_view: *mut AnyObject = msg_send![win, contentView];
                if content_view.is_null() {
                    continue;
                }
                let subviews: *mut AnyObject = msg_send![content_view, subviews];
                let sub_count: usize = msg_send![subviews, count];
                for s_idx in 0..sub_count {
                    let view: *mut AnyObject = msg_send![subviews, objectAtIndex: s_idx];
                    let layer: *mut AnyObject = msg_send![view, layer];
                    if layer.is_null() {
                        continue;
                    }
                    if let Some(metal_cls) = AnyClass::get(c"CAMetalLayer") {
                        let is_metal: Bool = msg_send![layer, isKindOfClass: metal_cls];
                        if is_metal.as_bool() {
                            return Some((win, view, layer));
                        }
                    }
                }
            }
            None
        }
    }

    /// Dispatches an in-process synthetic `NSEvent` key press directly to our
    /// offscreen `NSView` (never posted to the OS event queue).
    fn send_arrow_key(right: bool) {
        let Some((win, ns_view, _)) = find_window_view_layer() else {
            return;
        };
        unsafe {
            let Some(ns_event_cls) = AnyClass::get(c"NSEvent") else {
                return;
            };
            let Some(ns_string_cls) = AnyClass::get(c"NSString") else {
                return;
            };
            // macOS NSEventTypeKeyDown = 10, keyCode: Right = 124, Left = 123.
            let (utf16, key_code): (u16, u16) = if right { (0xF703, 124) } else { (0xF702, 123) };
            let chars: *mut AnyObject = msg_send![ns_string_cls, stringWithCharacters: &utf16 as *const u16, length: 1usize];
            let win_num: isize = msg_send![win, windowNumber];
            let event: *mut AnyObject = msg_send![
                ns_event_cls,
                keyEventWithType: 10usize,
                location: CgPoint { x: 0.0, y: 0.0 },
                modifierFlags: 0usize,
                timestamp: 0.0f64,
                windowNumber: win_num,
                context: ptr::null_mut::<AnyObject>(),
                characters: chars,
                charactersIgnoringModifiers: chars,
                isARepeat: Bool::NO,
                keyCode: key_code
            ];
            if !event.is_null() {
                let _: () = msg_send![ns_view, keyDown: event];
            }
        }
    }

    /// Dispatches an in-process synthetic scroll-wheel `NSEvent` directly to our
    /// offscreen `NSView` at `(x_pt, y_pt)` from the window's top-left corner.
    /// Never calls `CGEventPost` — zero desktop interaction.
    fn send_scroll_wheel(x_pt: f32, y_pt: f32, pixel_dy: i32) {
        let Some((win, ns_view, _)) = find_window_view_layer() else {
            return;
        };
        unsafe {
            let Some(ns_event_cls) = AnyClass::get(c"NSEvent") else {
                return;
            };
            // kCGScrollEventUnitPixel = 0
            let cg = CGEventCreateScrollWheelEvent(ptr::null(), 0, 1, pixel_dy);
            if cg.is_null() {
                return;
            }
            // Convert window-local top-left coordinates to global Quartz screen coords
            // so `native_event.locationInWindow()` maps back onto the target pane.
            let win_frame: CgRect = msg_send![win, frame];
            let screen: *mut AnyObject = msg_send![win, screen];
            let screen_h = if !screen.is_null() {
                let sf: CgRect = msg_send![screen, frame];
                sf.size.height
            } else {
                win_frame.size.height
            };
            let window_top_quartz = screen_h - (win_frame.origin.y + win_frame.size.height);
            CGEventSetLocation(
                cg,
                CgPoint {
                    x: win_frame.origin.x + f64::from(x_pt),
                    y: window_top_quartz + f64::from(y_pt),
                },
            );
            let event: *mut AnyObject = msg_send![ns_event_cls, eventWithCGEvent: cg];
            if !event.is_null() {
                let _: () = msg_send![ns_view, scrollWheel: event];
            }
            CFRelease(cg.cast());
        }
    }

    /// Triggers one warm-up offscreen `displayLayer:` draw so any `1ms`
    /// reduce-motion animation starts its clock before the captured draw.
    fn warmup_draw(width_pt: f32, height_pt: f32) {
        let Some((_win, ns_view, layer)) = find_window_view_layer() else {
            return;
        };
        unsafe {
            let _: () = msg_send![layer, setFramebufferOnly: Bool::NO];
            let scale: f64 = msg_send![layer, contentsScale];
            let scale = if scale > 0.0 { scale } else { 2.0 };
            let desired = CgSize {
                width: f64::from(width_pt) * scale,
                height: f64::from(height_pt) * scale,
            };
            let current: CgSize = msg_send![layer, drawableSize];
            if (current.width - desired.width).abs() > 0.5
                || (current.height - desired.height).abs() > 0.5
            {
                let _: () = msg_send![layer, setDrawableSize: desired];
            }
            CAPTURE_ARMED.with(|flag| flag.set(false));
            let _: () = msg_send![ns_view, displayLayer: layer];
        }
    }

    /// Triggers GPUI's offscreen `displayLayer:` draw, reads back the `MTLTexture`
    /// pixels from the captured `CAMetalDrawable`, and writes a PNG to `dest`.
    fn capture_current_frame(
        width_pt: f32,
        height_pt: f32,
        dest: &Path,
    ) -> Result<(u32, u32), String> {
        let (_win, ns_view, layer) = find_window_view_layer()
            .ok_or_else(|| "could not locate GPUI NSView/CAMetalLayer".to_string())?;

        unsafe {
            let _: () = msg_send![layer, setFramebufferOnly: Bool::NO];
            let scale: f64 = msg_send![layer, contentsScale];
            let scale = if scale > 0.0 { scale } else { 2.0 };
            let desired = CgSize {
                width: f64::from(width_pt) * scale,
                height: f64::from(height_pt) * scale,
            };
            let current: CgSize = msg_send![layer, drawableSize];
            if (current.width - desired.width).abs() > 0.5
                || (current.height - desired.height).abs() > 0.5
            {
                let _: () = msg_send![layer, setDrawableSize: desired];
            }

            // Clear any previous retained drawable and arm the capture hook.
            LAST_DRAWABLE.with(|slot| {
                let prev = slot.replace(ptr::null_mut());
                if !prev.is_null() {
                    let _: () = msg_send![prev, release];
                }
            });
            CAPTURE_ARMED.with(|flag| flag.set(true));

            // Synchronously triggers GPUI's `display_layer` -> `MetalRenderer::draw(scene)`.
            let _: () = msg_send![ns_view, displayLayer: layer];

            CAPTURE_ARMED.with(|flag| flag.set(false));

            // Wait briefly for the GPU command buffer to finish rasterizing.
            std::thread::sleep(Duration::from_millis(40));

            let drawable = LAST_DRAWABLE.with(|slot| slot.replace(ptr::null_mut()));
            if drawable.is_null() {
                return Err(format!(
                    "no CAMetalDrawable was acquired during offscreen draw for {}",
                    dest.display()
                ));
            }

            let texture: *mut AnyObject = msg_send![drawable, texture];
            if texture.is_null() {
                let _: () = msg_send![drawable, release];
                return Err(format!("drawable.texture was null for {}", dest.display()));
            }
            let tex_w: usize = msg_send![texture, width];
            let tex_h: usize = msg_send![texture, height];
            let bytes_per_row = tex_w * 4;
            let mut bgra = vec![0u8; bytes_per_row * tex_h];
            let region = MtlRegion {
                origin: MtlOrigin { x: 0, y: 0, z: 0 },
                size: MtlSize {
                    width: tex_w,
                    height: tex_h,
                    depth: 1,
                },
            };
            let _: () = msg_send![
                texture,
                getBytes: bgra.as_mut_ptr() as *mut c_void,
                bytesPerRow: bytes_per_row,
                fromRegion: region,
                mipmapLevel: 0usize
            ];
            let _: () = msg_send![drawable, release];

            // Convert BGRA8Unorm -> opaque RGBA8 for crisp PNG inspection.
            for px_chunk in bgra.as_chunks_mut::<4>().0 {
                px_chunk.swap(0, 2);
                px_chunk[3] = 255;
            }
            if let Some(parent) = dest.parent() {
                std::fs::create_dir_all(parent)
                    .map_err(|err| format!("mkdir {}: {err}", parent.display()))?;
            }
            let file = std::fs::File::create(dest)
                .map_err(|err| format!("failed to create {}: {err}", dest.display()))?;
            let writer = std::io::BufWriter::new(file);
            let encoder = image::codecs::png::PngEncoder::new_with_quality(
                writer,
                image::codecs::png::CompressionType::Fast,
                image::codecs::png::FilterType::Sub,
            );
            use image::ImageEncoder as _;
            encoder
                .write_image(
                    &bgra,
                    tex_w as u32,
                    tex_h as u32,
                    image::ExtendedColorType::Rgba8,
                )
                .map_err(|err| format!("failed to encode {}: {err}", dest.display()))?;
            Ok((tex_w as u32, tex_h as u32))
        }
    }

    fn set_theme(theme_id: ThemeId, cx: &mut App) {
        let tokens = ThemeTokens::builtin(&theme_id).expect("built-in theme");
        cx.update_global::<ThemeStore, _>(|store, _| {
            store.settings.select_theme(theme_id.clone(), tokens.mode);
            store.active = tokens;
        });
        cx.refresh_windows();
    }

    fn prepare_webapp_copy() -> (PathBuf, PathBuf) {
        let scratch = std::env::temp_dir().join(format!("und-qa-capture-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&scratch);
        let root = scratch.join("webapp");
        let repo = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
        copy_dir(&repo.join("fixtures/webapp"), &root);
        // Initialize git + one dirty edit so Changes tab has real content to render.
        let run_git = |args: &[&str]| {
            let _ = std::process::Command::new("git")
                .args(["-c", "user.name=QA", "-c", "user.email=qa@example.com"])
                .args(args)
                .current_dir(&root)
                .output();
        };
        run_git(&["init", "-q"]);
        run_git(&["add", "-A"]);
        run_git(&["commit", "-q", "-m", "Initial webapp"]);
        let api_file = root.join("src/api.ts");
        if let Ok(mut src) = std::fs::read_to_string(&api_file) {
            src.push_str("\nexport function qaHealthCheck() { return 'ok'; }\n");
            let _ = std::fs::write(&api_file, src);
        }
        (scratch, root)
    }

    fn prepare_explained_webapp_copy(scratch: &Path) -> PathBuf {
        let root = scratch.join("webapp-explained");
        let repo = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
        copy_dir(&repo.join("fixtures/webapp"), &root);
        if let Ok(report) = und_core::scan(&und_core::ScanOptions {
            root: root.clone(),
            db_path: None,
            force: true,
        }) {
            if let Ok(mut store) = und_core::store::Store::open(&report.db_path) {
                if let Ok(good) =
                    std::fs::read_to_string(repo.join("crates/core/tests/explain/good.json"))
                {
                    let _ = und_core::explain::apply_features(&mut store, &good, "Claude Code");
                    for key in [
                        "uploading-a-video",
                        "looking-at-past-scans",
                        "keeping-scans-on-the-server",
                    ] {
                        if let Ok(way) = std::fs::read_to_string(
                            repo.join(format!("crates/core/tests/explain/way-{key}.json")),
                        ) {
                            let _ = und_core::explain::apply_way(&mut store, key, &way);
                        }
                    }
                }
            }
        }
        root
    }

    fn prepare_notebook_copy(scratch: &Path, cfg_dir: &Path) -> PathBuf {
        let root = scratch.join("notebook-ds");
        let repo = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
        copy_dir(&repo.join("fixtures/notebook-ds"), &root);
        let shelf = und_core::screens::Shelf::at(cfg_dir);
        let _ = und_core::scan::scan_with_shelf(
            &und_core::ScanOptions {
                root: root.clone(),
                db_path: None,
                force: true,
            },
            &shelf,
        );
        root
    }

    fn copy_dir(from: &Path, to: &Path) {
        let _ = std::fs::create_dir_all(to);
        if let Ok(entries) = std::fs::read_dir(from) {
            for entry in entries.flatten() {
                let path = entry.path();
                let target = to.join(entry.file_name());
                if path.is_dir() {
                    copy_dir(&path, &target);
                } else {
                    let _ = std::fs::copy(&path, &target);
                }
            }
        }
    }

    pub fn run_offscreen_capture(out_dir: PathBuf, spike_only: bool) {
        let started = Instant::now();
        // Isolate config so QA capture never mutates the user's real settings.
        let cfg_dir =
            std::env::temp_dir().join(format!("und-qa-capture-cfg-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&cfg_dir);
        let _ = std::fs::create_dir_all(&cfg_dir);
        std::env::set_var("UND_SETTINGS_DIR", &cfg_dir);
        let _ = std::fs::create_dir_all(&out_dir);

        // Snap UI transitions in 1ms so every popover/tab settles immediately.
        crate::platform::set_less_motion(true);
        prohibit_activation();
        install_metal_drawable_hook();

        let (webapp_scratch, webapp_root) = prepare_webapp_copy();
        let explained_root = prepare_explained_webapp_copy(&webapp_scratch);
        let notebook_root = prepare_notebook_copy(&webapp_scratch, &cfg_dir);
        let out_for_closure = out_dir.clone();
        let webapp_for_closure = webapp_root.clone();
        let explained_for_closure = explained_root.clone();
        let notebook_for_closure = notebook_root.clone();

        Application::headless()
            .with_assets(UndAssets)
            .run(move |cx: &mut App| {
                let _ = crate::assets::load_bundled_fonts(cx);
                let settings = AppSettings {
                    less_motion: true,
                    sounds: false,
                    ..AppSettings::default()
                };
                cx.set_global(ThemeStore::new(settings, ThemeMode::Dark, false));
                // Offline idle UpdateCenter so General settings renders Updates rows
                // without hitting GitHub over the network.
                cx.set_global(crate::updates::center::UpdateCenter::real());
                crate::register_menus(cx);
                crate::cli_tool::start(cx);

                let sizes: &[(f32, f32, &str)] = if spike_only {
                    &[(1424.0, 838.0, "1424x838")]
                } else {
                    &[(1424.0, 838.0, "1424x838"), (1100.0, 720.0, "1100x720")]
                };
                let themes: &[(ThemeId, &str)] = if spike_only {
                    &[(ThemeId::StaticNoir, "dark")]
                } else {
                    &[
                        (ThemeId::StaticNoir, "dark"),
                        (ThemeId::CoastalLinen, "light"),
                    ]
                };

                let first_size = sizes[0];
                let mut opts = crate::platform::window_options(
                    "und",
                    size(px(first_size.0), px(first_size.1)),
                    size(px(760.0), px(540.0)),
                    crate::platform::GlassSupport::Opaque,
                    cx,
                );
                opts.window_bounds = Some(WindowBounds::Windowed(Bounds::new(
                    point(px(0.0), px(0.0)),
                    size(px(first_size.0), px(first_size.1)),
                )));
                opts.show = false;
                opts.focus = false;
                opts.is_movable = false;
                let handle = cx
                    .open_window(opts, |window, cx| {
                        cx.new(|cx| {
                            ShellWindow::new(None, false, LaunchOverrides::default(), window, cx)
                        })
                    })
                    .expect("failed to open offscreen ShellWindow");

                let sizes_vec: Vec<(f32, f32, &'static str)> = sizes.to_vec();
                let themes_vec: Vec<(ThemeId, &'static str)> = themes.to_vec();

                cx.spawn(async move |cx| {
                    let mut captured = 0usize;
                    let mut failures: Vec<String> = Vec::new();

                    let snap = |handle: &gpui::WindowHandle<ShellWindow>,
                                cx: &mut gpui::AsyncApp,
                                w: f32,
                                h: f32,
                                path: PathBuf,
                                captured: &mut usize,
                                failures: &mut Vec<String>| {
                        // First refresh + warm-up draw starts any 1ms `with_animation` at t=0.
                        let _ = handle.update(cx, |_view, window, _cx| window.refresh());
                        warmup_draw(w, h);
                        std::thread::sleep(Duration::from_millis(20));
                        // Second refresh marks the window dirty again so GPUI executes
                        // `MetalRenderer::draw` at t=1.0 (settled opacity & layout).
                        let _ = handle.update(cx, |_view, window, _cx| window.refresh());
                        match capture_current_frame(w, h, &path) {
                            Ok((tw, th)) => match verify_non_blank_png(&path) {
                                Ok((_, _, var)) => {
                                    eprintln!(
                                        "qa-capture: OK {} ({tw}x{th}, var={var:.1})",
                                        path.display()
                                    );
                                    *captured += 1;
                                }
                                Err(err) => {
                                    eprintln!("qa-capture: BLANK {err}");
                                    failures.push(err);
                                }
                            },
                            Err(err) => {
                                eprintln!("qa-capture: ERR {err}");
                                failures.push(err);
                            }
                        }
                    };

                    // First capture Welcome screen at every size & theme before loading a project.
                    for (w, h, size_tag) in &sizes_vec {
                        let _ = handle.update(cx, |_view, window, _cx| {
                            window.resize(size(px(*w), px(*h)));
                            window.refresh();
                        });
                        cx.background_executor()
                            .timer(Duration::from_millis(40))
                            .await;
                        for (theme_id, theme_tag) in &themes_vec {
                            let _ = cx.update(|cx| set_theme(theme_id.clone(), cx));
                            let _ = handle.update(cx, |_view, window, _cx| window.refresh());
                            cx.background_executor()
                                .timer(Duration::from_millis(30))
                                .await;
                            snap(
                                &handle,
                                cx,
                                *w,
                                *h,
                                out_for_closure.join(format!("welcome-{theme_tag}-{size_tag}.png")),
                                &mut captured,
                                &mut failures,
                            );
                        }
                    }

                    // Now open the webapp project once and wait for BOTH the project scan
                    // and the async git-diff refresh triggered by Ways In to settle so
                    // `ways_in-dark-1424x838.png` deterministically shows changed-file state.
                    let scan_path = webapp_for_closure.clone();
                    let _ = handle.update(cx, |view, _window, cx| {
                        view.start_scan(scan_path, cx);
                    });
                    for _ in 0..80 {
                        let loaded = handle
                            .update(cx, |view, window, cx| {
                                let done = view.ensure_project_changes_loaded(cx);
                                window.refresh();
                                done
                            })
                            .unwrap_or(false);
                        if loaded {
                            break;
                        }
                        cx.background_executor()
                            .timer(Duration::from_millis(50))
                            .await;
                    }
                    let _ = handle.update(cx, |_view, window, _cx| window.refresh());
                    cx.background_executor()
                        .timer(Duration::from_millis(80))
                        .await;

                    // Capture Ways In before dismissing it.
                    for (w, h, size_tag) in &sizes_vec {
                        let _ = handle.update(cx, |_view, window, _cx| {
                            window.resize(size(px(*w), px(*h)));
                            window.refresh();
                        });
                        cx.background_executor()
                            .timer(Duration::from_millis(40))
                            .await;
                        for (theme_id, theme_tag) in &themes_vec {
                            let _ = cx.update(|cx| set_theme(theme_id.clone(), cx));
                            let _ = handle.update(cx, |_view, window, _cx| window.refresh());
                            cx.background_executor()
                                .timer(Duration::from_millis(30))
                                .await;
                            snap(
                                &handle,
                                cx,
                                *w,
                                *h,
                                out_for_closure.join(format!("ways_in-{theme_tag}-{size_tag}.png")),
                                &mut captured,
                                &mut failures,
                            );
                        }
                    }

                    // Dismiss Ways In so Map/Story/Quiz/Changes/overlays are active.
                    let _ = handle.update(cx, |_view, window, cx| {
                        window.dispatch_action(Box::new(CloseOverlay), cx);
                        window.dispatch_action(Box::new(TabMap), cx);
                        window.refresh();
                    });
                    cx.background_executor()
                        .timer(Duration::from_millis(60))
                        .await;

                    for (w, h, size_tag) in &sizes_vec {
                        let _ = handle.update(cx, |_view, window, _cx| {
                            window.resize(size(px(*w), px(*h)));
                            window.refresh();
                        });
                        cx.background_executor()
                            .timer(Duration::from_millis(40))
                            .await;

                        for (theme_id, theme_tag) in &themes_vec {
                            let _ = cx.update(|cx| set_theme(theme_id.clone(), cx));

                            // 1. Map
                            let _ = handle.update(cx, |view, window, cx| {
                                view.close_themes(cx);
                                view.close_projects(cx);
                                view.close_search(window, cx);
                                window.dispatch_action(Box::new(TabMap), cx);
                                window.refresh();
                            });
                            cx.background_executor()
                                .timer(Duration::from_millis(40))
                                .await;
                            snap(
                                &handle,
                                cx,
                                *w,
                                *h,
                                out_for_closure.join(format!("map-{theme_tag}-{size_tag}.png")),
                                &mut captured,
                                &mut failures,
                            );

                            if !spike_only {
                                // 2. Story Step 1 & Step 4
                                let _ = handle.update(cx, |_view, window, cx| {
                                    window.dispatch_action(Box::new(TabStory), cx);
                                    window.refresh();
                                });
                                cx.background_executor()
                                    .timer(Duration::from_millis(40))
                                    .await;
                                snap(
                                    &handle,
                                    cx,
                                    *w,
                                    *h,
                                    out_for_closure
                                        .join(format!("story_step1-{theme_tag}-{size_tag}.png")),
                                    &mut captured,
                                    &mut failures,
                                );

                                // Advance Story 3 stops (Step 1 -> Step 4).
                                for _ in 0..3 {
                                    send_arrow_key(true);
                                }
                                let _ = handle.update(cx, |_view, window, _cx| window.refresh());
                                cx.background_executor()
                                    .timer(Duration::from_millis(40))
                                    .await;
                                snap(
                                    &handle,
                                    cx,
                                    *w,
                                    *h,
                                    out_for_closure
                                        .join(format!("story_step4-{theme_tag}-{size_tag}.png")),
                                    &mut captured,
                                    &mut failures,
                                );
                                // Step back to Step 1 for next theme/size pass.
                                for _ in 0..3 {
                                    send_arrow_key(false);
                                }

                                // 3. Quiz
                                let _ = handle.update(cx, |_view, window, cx| {
                                    window.dispatch_action(Box::new(TabQuiz), cx);
                                    window.refresh();
                                });
                                cx.background_executor()
                                    .timer(Duration::from_millis(40))
                                    .await;
                                snap(
                                    &handle,
                                    cx,
                                    *w,
                                    *h,
                                    out_for_closure
                                        .join(format!("quiz-{theme_tag}-{size_tag}.png")),
                                    &mut captured,
                                    &mut failures,
                                );

                                // 4. Changes
                                let _ = handle.update(cx, |_view, window, cx| {
                                    window.dispatch_action(Box::new(TabChanges), cx);
                                    window.refresh();
                                });
                                cx.background_executor()
                                    .timer(Duration::from_millis(260))
                                    .await;
                                snap(
                                    &handle,
                                    cx,
                                    *w,
                                    *h,
                                    out_for_closure
                                        .join(format!("changes-{theme_tag}-{size_tag}.png")),
                                    &mut captured,
                                    &mut failures,
                                );

                                // Back to Map for overlays.
                                let _ = handle.update(cx, |_view, window, cx| {
                                    window.dispatch_action(Box::new(TabMap), cx);
                                    window.refresh();
                                });
                            }

                            // 5. Settings: Themes, AI & Agents, General (top + scrolled bottom)
                            let _ = handle.update(cx, |view, window, cx| {
                                view.open_settings(SettingsSection::Themes, cx);
                                window.refresh();
                            });
                            cx.background_executor()
                                .timer(Duration::from_millis(40))
                                .await;
                            snap(
                                &handle,
                                cx,
                                *w,
                                *h,
                                out_for_closure
                                    .join(format!("settings_themes-{theme_tag}-{size_tag}.png")),
                                &mut captured,
                                &mut failures,
                            );

                            let _ = handle.update(cx, |view, window, cx| {
                                view.open_settings(SettingsSection::Agents, cx);
                                window.refresh();
                            });
                            cx.background_executor()
                                .timer(Duration::from_millis(40))
                                .await;
                            snap(
                                &handle,
                                cx,
                                *w,
                                *h,
                                out_for_closure
                                    .join(format!("settings_agents-{theme_tag}-{size_tag}.png")),
                                &mut captured,
                                &mut failures,
                            );

                            let _ = handle.update(cx, |view, window, cx| {
                                view.open_settings(SettingsSection::General, cx);
                                window.refresh();
                            });
                            cx.background_executor()
                                .timer(Duration::from_millis(40))
                                .await;
                            snap(
                                &handle,
                                cx,
                                *w,
                                *h,
                                out_for_closure.join(format!(
                                    "settings_general_top-{theme_tag}-{size_tag}.png"
                                )),
                                &mut captured,
                                &mut failures,
                            );

                            // Scroll General settings right pane downward to show bottom rows.
                            // Settings card sits at right=16, width=560 -> right pane center ~ w - 210, y ~ 240.
                            for _ in 0..4 {
                                send_scroll_wheel(*w - 210.0, 240.0, -140);
                            }
                            let _ = handle.update(cx, |_view, window, _cx| window.refresh());
                            cx.background_executor()
                                .timer(Duration::from_millis(40))
                                .await;
                            snap(
                                &handle,
                                cx,
                                *w,
                                *h,
                                out_for_closure.join(format!(
                                    "settings_general_bottom-{theme_tag}-{size_tag}.png"
                                )),
                                &mut captured,
                                &mut failures,
                            );

                            let _ = handle.update(cx, |view, window, cx| {
                                view.close_themes(cx);
                                // Reset map zoom in case scroll events over an unscrollable
                                // popover bubbled to the canvas behind it.
                                window.dispatch_action(Box::new(ZoomFit), cx);
                                window.refresh();
                            });

                            if !spike_only {
                                // 6. Projects popover
                                let _ = handle.update(cx, |view, window, cx| {
                                    view.toggle_projects(cx);
                                    window.refresh();
                                });
                                cx.background_executor()
                                    .timer(Duration::from_millis(40))
                                    .await;
                                snap(
                                    &handle,
                                    cx,
                                    *w,
                                    *h,
                                    out_for_closure.join(format!(
                                        "projects_popover-{theme_tag}-{size_tag}.png"
                                    )),
                                    &mut captured,
                                    &mut failures,
                                );
                                let _ = handle.update(cx, |view, window, cx| {
                                    view.close_projects(cx);
                                    window.refresh();
                                });

                                // 7. Search modal
                                let _ = handle.update(cx, |view, window, cx| {
                                    view.open_search(window, cx);
                                    window.refresh();
                                });
                                cx.background_executor()
                                    .timer(Duration::from_millis(40))
                                    .await;
                                snap(
                                    &handle,
                                    cx,
                                    *w,
                                    *h,
                                    out_for_closure
                                        .join(format!("search_modal-{theme_tag}-{size_tag}.png")),
                                    &mut captured,
                                    &mut failures,
                                );
                                let _ = handle.update(cx, |view, window, cx| {
                                    view.close_search(window, cx);
                                    window.refresh();
                                });
                            }

                            // 8. Ask bar overlay on Map
                            let _ = handle.update(cx, |view, window, cx| {
                                view.qa_open_ask_bar(
                                    Some("how does uploading a video reach the server?"),
                                    window,
                                    cx,
                                );
                                window.refresh();
                            });
                            cx.background_executor()
                                .timer(Duration::from_millis(40))
                                .await;
                            snap(
                                &handle,
                                cx,
                                *w,
                                *h,
                                out_for_closure.join(format!("ask_bar-{theme_tag}-{size_tag}.png")),
                                &mut captured,
                                &mut failures,
                            );
                            let _ = handle.update(cx, |view, window, cx| {
                                view.qa_close_ask_bar(window, cx);
                                window.refresh();
                            });
                        }
                    }

                    // --- Pass 2: Explained webapp (Story explained + Layered Walkthroughs) ---
                    let exp_path = explained_for_closure.clone();
                    let _ = handle.update(cx, |view, _window, cx| {
                        view.start_scan(exp_path.clone(), cx);
                    });
                    for _ in 0..120 {
                        let loaded = handle
                            .update(cx, |view, window, _cx| {
                                let done = view.qa_project_ready(&exp_path);
                                window.refresh();
                                done
                            })
                            .unwrap_or(false);
                        if loaded {
                            break;
                        }
                        cx.background_executor()
                            .timer(Duration::from_millis(40))
                            .await;
                    }
                    let _ = handle.update(cx, |_view, window, cx| {
                        window.dispatch_action(Box::new(CloseOverlay), cx);
                        window.dispatch_action(Box::new(TabMap), cx);
                        window.refresh();
                    });
                    cx.background_executor()
                        .timer(Duration::from_millis(60))
                        .await;

                    for (w, h, size_tag) in &sizes_vec {
                        let _ = handle.update(cx, |_view, window, _cx| {
                            window.resize(size(px(*w), px(*h)));
                            window.refresh();
                        });
                        cx.background_executor()
                            .timer(Duration::from_millis(40))
                            .await;

                        for (theme_id, theme_tag) in &themes_vec {
                            let _ = cx.update(|cx| set_theme(theme_id.clone(), cx));

                            // 9. Explained full-canvas 3D Story
                            let _ = handle.update(cx, |view, window, cx| {
                                view.qa_stop_walk(cx);
                                window.dispatch_action(Box::new(TabStory), cx);
                                window.refresh();
                            });
                            cx.background_executor()
                                .timer(Duration::from_millis(50))
                                .await;
                            snap(
                                &handle,
                                cx,
                                *w,
                                *h,
                                out_for_closure
                                    .join(format!("story_explained-{theme_tag}-{size_tag}.png")),
                                &mut captured,
                                &mut failures,
                            );

                            // 10. Layered Walkthrough — Conceptual Stage first
                            let _ = handle.update(cx, |view, window, cx| {
                                window.dispatch_action(Box::new(TabMap), cx);
                                let _ = view.qa_start_feature_walk(cx);
                                view.qa_set_walk_code(false, cx);
                                window.refresh();
                            });
                            cx.background_executor()
                                .timer(Duration::from_millis(50))
                                .await;
                            snap(
                                &handle,
                                cx,
                                *w,
                                *h,
                                out_for_closure
                                    .join(format!("walkthrough_stage-{theme_tag}-{size_tag}.png")),
                                &mut captured,
                                &mut failures,
                            );

                            // 11. Layered Walkthrough — Show code open
                            let _ = handle.update(cx, |view, window, cx| {
                                view.qa_set_walk_code(true, cx);
                                window.refresh();
                            });
                            cx.background_executor()
                                .timer(Duration::from_millis(40))
                                .await;
                            snap(
                                &handle,
                                cx,
                                *w,
                                *h,
                                out_for_closure
                                    .join(format!("walkthrough_code-{theme_tag}-{size_tag}.png")),
                                &mut captured,
                                &mut failures,
                            );
                            let _ = handle.update(cx, |view, window, cx| {
                                view.qa_stop_walk(cx);
                                window.refresh();
                            });
                        }
                    }

                    // --- Pass 3: Jupyter Notebook / Data Science (`fixtures/notebook-ds`) ---
                    let nb_path = notebook_for_closure.clone();
                    let _ = handle.update(cx, |view, _window, cx| {
                        view.start_scan(nb_path.clone(), cx);
                    });
                    for _ in 0..120 {
                        let loaded = handle
                            .update(cx, |view, window, _cx| {
                                let done = view.qa_project_ready(&nb_path);
                                window.refresh();
                                done
                            })
                            .unwrap_or(false);
                        if loaded {
                            break;
                        }
                        cx.background_executor()
                            .timer(Duration::from_millis(40))
                            .await;
                    }
                    let _ = handle.update(cx, |_view, window, cx| {
                        window.dispatch_action(Box::new(CloseOverlay), cx);
                        window.dispatch_action(Box::new(TabMap), cx);
                        window.refresh();
                    });
                    cx.background_executor()
                        .timer(Duration::from_millis(60))
                        .await;

                    for (w, h, size_tag) in &sizes_vec {
                        let _ = handle.update(cx, |_view, window, _cx| {
                            window.resize(size(px(*w), px(*h)));
                            window.refresh();
                        });
                        cx.background_executor()
                            .timer(Duration::from_millis(40))
                            .await;

                        for (theme_id, theme_tag) in &themes_vec {
                            let _ = cx.update(|cx| set_theme(theme_id.clone(), cx));

                            // 12. Notebook 3D pipeline map (real PNG plot + native DataFrame table)
                            let _ = handle.update(cx, |view, window, cx| {
                                view.qa_close_visual_lightbox(cx);
                                window.dispatch_action(Box::new(TabMap), cx);
                                window.refresh();
                            });
                            cx.background_executor()
                                .timer(Duration::from_millis(50))
                                .await;
                            snap(
                                &handle,
                                cx,
                                *w,
                                *h,
                                out_for_closure
                                    .join(format!("notebook_map-{theme_tag}-{size_tag}.png")),
                                &mut captured,
                                &mut failures,
                            );

                            // 13. Visual Inspector Lightbox — Native DataFrame Table + Cell Code
                            let opened_table = handle
                                .update(cx, |view, window, cx| {
                                    let ok = view.qa_open_visual_lightbox(true, cx);
                                    window.refresh();
                                    ok
                                })
                                .unwrap_or(false);
                            if !opened_table {
                                failures.push(format!(
                                    "failed to open native DataFrame table lightbox ({theme_tag}-{size_tag})"
                                ));
                            } else {
                                cx.background_executor()
                                    .timer(Duration::from_millis(40))
                                    .await;
                                snap(
                                    &handle,
                                    cx,
                                    *w,
                                    *h,
                                    out_for_closure.join(format!(
                                        "visual_lightbox_table-{theme_tag}-{size_tag}.png"
                                    )),
                                    &mut captured,
                                    &mut failures,
                                );
                            }

                            // 14. Visual Inspector Lightbox — Notebook PNG Plot + Cell Code
                            let opened_plot = handle
                                .update(cx, |view, window, cx| {
                                    let ok = view.qa_open_visual_lightbox(false, cx);
                                    window.refresh();
                                    ok
                                })
                                .unwrap_or(false);
                            if !opened_plot {
                                failures.push(format!(
                                    "failed to open notebook plot lightbox ({theme_tag}-{size_tag})"
                                ));
                            } else {
                                cx.background_executor()
                                    .timer(Duration::from_millis(40))
                                    .await;
                                snap(
                                    &handle,
                                    cx,
                                    *w,
                                    *h,
                                    out_for_closure.join(format!(
                                        "visual_lightbox_plot-{theme_tag}-{size_tag}.png"
                                    )),
                                    &mut captured,
                                    &mut failures,
                                );
                            }
                            let _ = handle.update(cx, |view, window, cx| {
                                view.qa_close_visual_lightbox(cx);
                                window.refresh();
                            });
                        }
                    }

                    let _ = std::fs::remove_dir_all(&webapp_scratch);
                    let _ = std::fs::remove_dir_all(&cfg_dir);
                    eprintln!(
                        "qa-capture: finished {captured} frames in {:.2}s, {} failures",
                        started.elapsed().as_secs_f64(),
                        failures.len()
                    );
                    if failures.is_empty() {
                        std::process::exit(0);
                    } else {
                        for err in &failures {
                            eprintln!("  FAIL: {err}");
                        }
                        std::process::exit(1);
                    }
                })
                .detach();
            });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Opt-in offscreen full-window PNG capture across all key screens,
    /// both window sizes (`1424x838`, `1100x720`), and both themes (`dark`, `light`).
    ///
    /// Run with:
    /// ```text
    /// UND_QA_PNG_OUT=/tmp/und-qa-pngs \
    ///   cargo test -p und-app-gpui qa_capture_all_screens -- --ignored --nocapture
    /// ```
    #[test]
    #[ignore]
    fn qa_capture_all_screens() {
        let Ok(out) = std::env::var("UND_QA_PNG_OUT") else {
            eprintln!("UND_QA_PNG_OUT is not set: nothing to capture");
            return;
        };
        let out_dir = PathBuf::from(out);
        let spike_only = std::env::var_os("UND_QA_SPIKE").is_some();

        // Run via `cargo run --bin und-gpui` so AppKit/Metal runs on the real
        // OS main thread (cargo test runs `#[test]` on a worker thread) and
        // works across any `CARGO_TARGET_DIR` / Rust build-dir layout.
        let mut cmd = std::process::Command::new(env!("CARGO"));
        cmd.args([
            "run",
            "--quiet",
            "-p",
            "und-app-gpui",
            "--bin",
            "und-gpui",
            "--",
            "--qa-capture",
        ])
        .arg(&out_dir);
        if spike_only {
            cmd.arg("--qa-spike");
        }
        let status = cmd
            .status()
            .expect("failed to launch cargo run und-gpui --qa-capture");
        assert!(
            status.success(),
            "und-gpui --qa-capture exited with {status}"
        );

        let screens: &[&str] = if spike_only {
            &[
                "welcome",
                "ways_in",
                "map",
                "ask_bar",
                "story_explained",
                "walkthrough_stage",
                "walkthrough_code",
                "notebook_map",
                "visual_lightbox_table",
                "visual_lightbox_plot",
                "settings_themes",
                "settings_agents",
                "settings_general_top",
                "settings_general_bottom",
            ]
        } else {
            &[
                "welcome",
                "ways_in",
                "map",
                "story_step1",
                "story_step4",
                "story_explained",
                "quiz",
                "changes",
                "ask_bar",
                "walkthrough_stage",
                "walkthrough_code",
                "notebook_map",
                "visual_lightbox_table",
                "visual_lightbox_plot",
                "settings_themes",
                "settings_agents",
                "settings_general_top",
                "settings_general_bottom",
                "projects_popover",
                "search_modal",
            ]
        };
        let themes: &[&str] = if spike_only {
            &["dark"]
        } else {
            &["dark", "light"]
        };
        let sizes: &[&str] = if spike_only {
            &["1424x838"]
        } else {
            &["1424x838", "1100x720"]
        };

        for size_tag in sizes {
            for theme_tag in themes {
                for screen in screens {
                    let name = format!("{screen}-{theme_tag}-{size_tag}.png");
                    let path = out_dir.join(&name);
                    let (w, h, var) = verify_non_blank_png(&path).unwrap_or_else(|e| panic!("{e}"));
                    eprintln!("verified {name}: {w}x{h} (variance={var:.1})");
                }
            }
        }
    }
}
