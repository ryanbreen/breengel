//! The screens.

use core::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use breengel_stream::Mode;

use super::objc::{pool, string, text, to_array, Id};

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGMainDisplayID() -> u32;
    fn CGDisplayCopyDisplayMode(display: u32) -> *const core::ffi::c_void;
    fn CGDisplayModeGetWidth(mode: *const core::ffi::c_void) -> usize;
    fn CGDisplayModeGetPixelWidth(mode: *const core::ffi::c_void) -> usize;
    fn CGDisplayModeGetPixelHeight(mode: *const core::ffi::c_void) -> usize;
    fn CGDisplayModeRelease(mode: *const core::ffi::c_void);
}

/// The scale that windows or `gpu::set_mode` chose, or 0.
static SCALE: AtomicU32 = AtomicU32::new(0);
/// The width and the height of the screen, in one word.
static SIZE: AtomicU64 = AtomicU64::new(0);

/// The screen of the window used last, or the main one, or a picture of a screen when the program runs
/// where there is none.
pub fn mode() -> Mode {
    if SIZE.load(Ordering::Relaxed) == 0 {
        // SAFETY: Core Graphics' functions, with the mode that was copied, which is let go of.
        let (width, height, scale) = unsafe {
            let mode = CGDisplayCopyDisplayMode(CGMainDisplayID());
            if mode.is_null() {
                (1920, 1080, 1)
            } else {
                let (w, h) = (CGDisplayModeGetPixelWidth(mode), CGDisplayModeGetPixelHeight(mode));
                let scale = if w >= 2 * CGDisplayModeGetWidth(mode).max(1) { 2 } else { 1 };
                CGDisplayModeRelease(mode);
                (w as u32, h as u32, scale)
            }
        };
        SIZE.store(u64::from(width) << 32 | u64::from(height), Ordering::Relaxed);
        let _ = SCALE.compare_exchange(0, scale, Ordering::Relaxed, Ordering::Relaxed);
    }
    let size = SIZE.load(Ordering::Relaxed);
    Mode { width: (size >> 32) as u32, height: size as u32, scale: SCALE.load(Ordering::Relaxed).max(1) }
}

pub(super) fn set_scale(scale: u32) {
    mode();
    SCALE.store(scale, Ordering::Relaxed);
}

/// A window moved to, or is used on, a screen of this size and scale.
pub(super) fn now_on(width: u32, height: u32, scale: u32) {
    SIZE.store(u64::from(width) << 32 | u64::from(height), Ordering::Relaxed);
    SCALE.store(scale, Ordering::Relaxed);
}

/// Whether the user chose dark windows.
pub fn dark() -> bool {
    pool(|| {
        let app = msg![class!("NSApplication"), "sharedApplication"; Id];
        let names = to_array(&[string("NSAppearanceNameAqua"), string("NSAppearanceNameDarkAqua")]);
        let best = msg![msg![app, "effectiveAppearance"; Id], "bestMatchFromAppearancesWithNames:", names; Id];
        text(best) == "NSAppearanceNameDarkAqua"
    })
}

/// Have the frames of this program's windows dark, or light, whatever the user chose: for a program
/// that has one look. It is called on the main thread.
pub fn keep_dark(dark: bool) {
    if !super::turns::is_main_thread() {
        return;
    }
    pool(|| {
        let app = msg![class!("NSApplication"), "sharedApplication"; Id];
        let name = string(if dark { "NSAppearanceNameDarkAqua" } else { "NSAppearanceNameAqua" });
        msg![app, "setAppearance:", msg![class!("NSAppearance"), "appearanceNamed:", name; Id]];
    });
}
