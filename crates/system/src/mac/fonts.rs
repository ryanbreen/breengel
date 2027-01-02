//! Where fonts and settings are.
//!
//! A bundle brings its fonts in `Resources/fonts`. A program outside a bundle looks beside itself, and
//! at `BREENGEL_FONTS`. The Mac's own fonts are found by name with Core Text, which is used for that
//! alone: BreenGL reads and draws every font itself.

use std::ffi::c_void;
use std::path::PathBuf;

use super::objc::{pool, string, text, Id, NIL};

#[link(name = "CoreText", kind = "framework")]
unsafe extern "C" {
    static kCTFontURLAttribute: Id;
    fn CTFontDescriptorCreateWithNameAndSize(name: Id, size: f64) -> *mut c_void;
    fn CTFontDescriptorCopyAttribute(descriptor: *mut c_void, attribute: Id) -> Id;
}
#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFRelease(object: *mut c_void);
}

/// A file that came with the program, in its folder of fonts.
fn bundled(name: &str) -> Option<PathBuf> {
    let program = std::env::current_exe().ok()?;
    let here = program.parent()?;
    let folders = [std::env::var_os("BREENGEL_FONTS").map(PathBuf::from), Some(here.join("../Resources/fonts")), Some(here.join("fonts"))];
    folders.into_iter().flatten().map(|folder| folder.join(name)).find(|file| file.is_file())
}

/// The font for text, unless the user chose another.
pub fn display() -> String {
    found("DejaVuSans.ttf", "Arial")
}
/// The font for text in columns.
pub fn mono() -> String {
    found("DejaVuSansMono.ttf", "AndaleMono")
}
fn found(file: &str, name: &str) -> String {
    bundled(file).or_else(|| named(name)).unwrap_or_else(|| file.into()).to_string_lossy().into_owned()
}

/// The file of a font of the Mac's, by its PostScript name.
pub fn named(name: &str) -> Option<PathBuf> {
    pool(|| {
        // SAFETY: Core Text's functions. Both results are ours to let go of, the second as an object.
        let (url, real) = unsafe {
            let descriptor = CTFontDescriptorCreateWithNameAndSize(string(name), 0.0);
            if descriptor.is_null() {
                return None;
            }
            let url = CTFontDescriptorCopyAttribute(descriptor, kCTFontURLAttribute);
            CFRelease(descriptor);
            (url, url != NIL)
        };
        if !real {
            return None;
        }
        let path = text(msg![url, "path"; Id]);
        msg![url, "release"];
        Some(path.into())
    })
}

/// A file of BreenGL's settings, which a user may make: the fonts in `etc/fonts.conf`, and the look in
/// `etc/bwm.conf`.
pub fn config_file(path: &str) -> PathBuf {
    let root = std::env::var_os("BREENGEL_CONFIG").map(PathBuf::from);
    root.unwrap_or_else(|| PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join("Library/Application Support/BreenGL")).join(path)
}
