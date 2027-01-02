//! The places that a file picker offers, and the exchange of two files or folders.

use std::ffi::{c_char, c_uint, CString};
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

unsafe extern "C" {
    fn renamex_np(from: *const c_char, to: *const c_char, flags: c_uint) -> i32;
}

/// Exchange what two names of one disk stand for, in one step: each name has one of the two at every moment. An
/// error when one of them is not there, or when the disk cannot do it.
pub fn exchange(a: &Path, b: &Path) -> io::Result<()> {
    const RENAME_SWAP: c_uint = 2;
    let (a, b) = (CString::new(a.as_os_str().as_bytes())?, CString::new(b.as_os_str().as_bytes())?);
    // SAFETY: both are strings that end with a zero, and live through the call, which keeps neither.
    match unsafe { renamex_np(a.as_ptr(), b.as_ptr(), RENAME_SWAP) } {
        0 => Ok(()),
        _ => Err(io::Error::last_os_error()),
    }
}

/// What a place is, for its icon.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Home,
    Folder,
    Shared,
    Computer,
}

/// The user's folders, the other volumes, and the whole disk, each with its name.
pub fn places(home: &Path) -> Vec<(String, PathBuf, Kind)> {
    let mut out = vec![("Home".to_string(), home.to_path_buf(), Kind::Home)];
    // macOS asks the user before a program reads one of these, so that they are not looked into here.
    out.extend(["Desktop", "Documents", "Downloads"].map(|name| (name.to_string(), home.join(name), Kind::Folder)));
    let volumes = std::fs::read_dir("/Volumes").into_iter().flatten().flatten();
    // The disk that the Mac started from is a link there.
    out.extend(volumes.filter(|v| v.file_type().is_ok_and(|t| t.is_dir()))
        .map(|v| (v.file_name().to_string_lossy().into_owned(), v.path(), Kind::Shared)));
    out.push(("Computer".to_string(), "/".into(), Kind::Computer));
    out
}
