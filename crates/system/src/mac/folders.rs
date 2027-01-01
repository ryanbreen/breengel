//! The places that a file picker offers.

use std::path::{Path, PathBuf};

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
