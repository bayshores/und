//! macOS AppKit / CoreGraphics / Metal offscreen capture FFI primitives.
//!
//! Strictly obeys the no-desktop-control rule: sets
//! `NSApplicationActivationPolicyProhibited`, swizzles `CAMetalLayer.nextDrawable`
//! in-process to read back offscreen `MTLTexture` bytes, and dispatches synthetic
//! key/scroll `NSEvent`s directly to the offscreen `NSView` without ever calling
//! `CGEventPost`.

use std::cell::Cell;
use std::ffi::c_void;
use std::path::Path;
use std::ptr;
use std::time::Duration;

use objc2::encode::{Encode, Encoding, RefEncode};
use objc2::ffi::{self, objc_retain};
use objc2::runtime::{AnyClass, AnyObject, Bool, Imp, Sel};
use objc2::{msg_send, sel};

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
    const ENCODING: Encoding = Encoding::Struct("CGRect", &[CgPoint::ENCODING, CgSize::ENCODING]);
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

type NextDrawableFn = unsafe extern "C-unwind" fn(*mut AnyObject, Sel) -> *mut AnyObject;

thread_local! {
    static CAPTURE_ARMED: Cell<bool> = const { Cell::new(false) };
    static LAST_DRAWABLE: Cell<*mut AnyObject> = const { Cell::new(ptr::null_mut()) };
}

static mut ORIG_NEXT_DRAWABLE: Option<Imp> = None;

unsafe extern "C-unwind" fn hooked_next_drawable(this: *mut AnyObject, sel: Sel) -> *mut AnyObject {
    let orig = unsafe { ORIG_NEXT_DRAWABLE.expect("original nextDrawable IMP") };
    let orig_fn: NextDrawableFn = unsafe { std::mem::transmute::<Imp, NextDrawableFn>(orig) };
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

pub(super) fn install_metal_drawable_hook() {
    unsafe {
        let Some(cls) = AnyClass::get(c"CAMetalLayer") else {
            panic!("CAMetalLayer class not found");
        };
        let method = ffi::class_getInstanceMethod(cls, sel!(nextDrawable));
        assert!(
            !method.is_null(),
            "CAMetalLayer.nextDrawable method missing"
        );
        let new_imp: Imp =
            std::mem::transmute::<NextDrawableFn, Imp>(hooked_next_drawable as NextDrawableFn);
        let old_imp = ffi::method_setImplementation(method, new_imp)
            .expect("failed to swizzle CAMetalLayer.nextDrawable");
        ORIG_NEXT_DRAWABLE = Some(old_imp);
    }
}

/// Sets `NSApplicationActivationPolicyProhibited` (2) before GPUI boots so
/// the process never gets a Dock icon, menu bar ownership, or window focus.
pub(super) fn prohibit_activation() {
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

/// Configures `framebufferOnly = NO` and aligns `drawableSize` with `(width_pt, height_pt)`.
unsafe fn prepare_metal_layer(layer: *mut AnyObject, width_pt: f32, height_pt: f32) {
    let _: () = msg_send![layer, setFramebufferOnly: Bool::NO];
    let scale: f64 = msg_send![layer, contentsScale];
    let scale = if scale > 0.0 { scale } else { 2.0 };
    let desired = CgSize {
        width: f64::from(width_pt) * scale,
        height: f64::from(height_pt) * scale,
    };
    let current: CgSize = msg_send![layer, drawableSize];
    if (current.width - desired.width).abs() > 0.5 || (current.height - desired.height).abs() > 0.5
    {
        let _: () = msg_send![layer, setDrawableSize: desired];
    }
}

/// Dispatches an in-process synthetic `NSEvent` key press directly to our
/// offscreen `NSView` (never posted to the OS event queue).
pub(super) fn send_arrow_key(right: bool) {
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
        let chars: *mut AnyObject = msg_send![
            ns_string_cls,
            stringWithCharacters: &utf16 as *const u16,
            length: 1usize
        ];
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
pub(super) fn send_scroll_wheel(x_pt: f32, y_pt: f32, pixel_dy: i32) {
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
pub(super) fn warmup_draw(width_pt: f32, height_pt: f32) {
    let Some((_win, ns_view, layer)) = find_window_view_layer() else {
        return;
    };
    unsafe {
        prepare_metal_layer(layer, width_pt, height_pt);
        CAPTURE_ARMED.with(|flag| flag.set(false));
        let _: () = msg_send![ns_view, displayLayer: layer];
    }
}

/// Triggers GPUI's offscreen `displayLayer:` draw, reads back the `MTLTexture`
/// pixels from the captured `CAMetalDrawable`, and writes a PNG to `dest`.
pub(super) fn capture_current_frame(
    width_pt: f32,
    height_pt: f32,
    dest: &Path,
) -> Result<(u32, u32), String> {
    let (_win, ns_view, layer) = find_window_view_layer()
        .ok_or_else(|| "could not locate GPUI NSView/CAMetalLayer".to_string())?;

    unsafe {
        prepare_metal_layer(layer, width_pt, height_pt);

        LAST_DRAWABLE.with(|slot| {
            let prev = slot.replace(ptr::null_mut());
            if !prev.is_null() {
                let _: () = msg_send![prev, release];
            }
        });
        CAPTURE_ARMED.with(|flag| flag.set(true));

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
