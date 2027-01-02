//! Where fonts and settings are.
//!
//! A bundle brings its fonts in `Resources/fonts`. A program outside a bundle looks beside itself, and
//! at `BREENGEL_FONTS`. The Mac's own fonts are found with Core Text, by name or by the text that they are
//! to show, and it is used for that alone: BreenGL reads, shapes, and draws every font itself.

use std::ffi::c_void;
use std::io;
use std::os::fd::AsRawFd;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use super::objc::{pool, string, text, Id, NIL};
pub use crate::shared::font_file::{FontBytes, FontFile};

#[link(name = "CoreText", kind = "framework")]
unsafe extern "C" {
    static kCTFontURLAttribute: Id;
    static kCTFontNameAttribute: Id;
    fn CTFontCreateUIFontForLanguage(kind: u32, size: f64, language: Id) -> *mut c_void;
    fn CTFontCreateForString(font: *mut c_void, text: Id, range: CfRange) -> *mut c_void;
    fn CTFontCopyAttribute(font: *mut c_void, attribute: Id) -> Id;
    fn CTFontDescriptorCreateWithNameAndSize(name: Id, size: f64) -> *mut c_void;
    fn CTFontDescriptorCopyAttribute(descriptor: *mut c_void, attribute: Id) -> Id;
}
#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFRelease(object: *mut c_void);
}

#[repr(C)]
struct CfRange {
    location: isize,
    length: isize,
}
unsafe extern "C" {
    fn mmap(address: *mut c_void, length: usize, protection: i32, flags: i32, fd: i32, offset: i64) -> *mut c_void;
    fn munmap(address: *mut c_void, length: usize) -> i32;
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

/// The fonts that may show `wanted`, the best first: the one that the Mac itself would take beside its own font for text, in
/// the order of the user's languages, and then others that it has, for where the first cannot be read.
pub fn holding(wanted: &str) -> Vec<FontFile> {
    const SYSTEM: u32 = 2;
    const OTHERS: [&str; 6] = ["HiraginoSansGB-W3", "HiraginoSans-W3", "AppleSDGothicNeo-Regular", "STHeitiTC-Light", "ArialUnicodeMS", "AppleSymbols"];
    let first = pool(|| {
        // SAFETY: Core Text's functions, each with what it takes. What they create or copy is let go of here.
        unsafe {
            let plain = CTFontCreateUIFontForLanguage(SYSTEM, 14.0, NIL);
            if plain.is_null() {
                return None;
            }
            let string = string(wanted);
            let all = CfRange { location: 0, length: msg![string, "length"; usize] as isize };
            let found = CTFontCreateForString(plain, string, all);
            CFRelease(plain);
            if found.is_null() {
                return None;
            }
            let (url, name) = (CTFontCopyAttribute(found, kCTFontURLAttribute), CTFontCopyAttribute(found, kCTFontNameAttribute));
            CFRelease(found);
            let file = (url != NIL && name != NIL).then(|| FontFile { path: text(msg![url, "path"; Id]).into(), name: text(name) });
            msg![url, "release"];
            msg![name, "release"];
            // The last resort shows a box for every character there is.
            file.filter(|f| !f.name.contains("LastResort"))
        }
    });
    let others = OTHERS.iter().filter_map(|name| Some(FontFile { path: named(name)?, name: (*name).into() }));
    first.into_iter().chain(others).collect()
}

/// A file that is mapped. Its pages are read when they are looked at, and are the system's to drop.
struct Mapped(*mut c_void, usize);
// SAFETY: memory that nobody writes to.
unsafe impl Send for Mapped {}
// SAFETY: the same.
unsafe impl Sync for Mapped {}
impl AsRef<[u8]> for Mapped {
    fn as_ref(&self) -> &[u8] {
        // SAFETY: that many bytes are mapped there until this is dropped, and the file cannot change (`open`).
        unsafe { core::slice::from_raw_parts(self.0.cast(), self.1) }
    }
}
impl Drop for Mapped {
    fn drop(&mut self) {
        // SAFETY: what `open` mapped, once.
        unsafe { munmap(self.0, self.1) };
    }
}

/// The bytes of a font's file. One of the system's own, which may have 190 MB, takes no memory until it is read: those
/// are on a volume that is sealed, so they do not change. Any other is read whole.
pub fn open(path: &Path) -> io::Result<FontBytes> {
    if !path.starts_with("/System/Library/Fonts") || path.components().any(|c| c.as_os_str() == "..") {
        return Ok(Arc::new(std::fs::read(path)?));
    }
    const READ: i32 = 1;
    const PRIVATE: i32 = 2;
    let file = std::fs::File::open(path)?;
    let len = usize::try_from(file.metadata()?.len()).map_err(io::Error::other)?;
    if len == 0 {
        return Ok(Arc::new([0u8; 0]));
    }
    // SAFETY: new memory over an open file, of its length. It stays when the file is closed.
    let base = unsafe { mmap(core::ptr::null_mut(), len, READ, PRIVATE, file.as_raw_fd(), 0) };
    if base as isize == -1 {
        return Err(io::Error::last_os_error());
    }
    Ok(Arc::new(Mapped(base, len)))
}

/// A file of BreenGL's settings, which a user may make: the fonts in `etc/fonts.conf`, and the look in
/// `etc/bwm.conf`.
pub fn config_file(path: &str) -> PathBuf {
    let root = std::env::var_os("BREENGEL_CONFIG").map(PathBuf::from);
    root.unwrap_or_else(|| PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join("Library/Application Support/BreenGL")).join(path)
}
