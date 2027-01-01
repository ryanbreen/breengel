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

const SHARE: &str = "/mnt/shared";

/// Home, Shared while the share is mounted, and Computer.
pub fn places(home: &Path) -> Vec<(String, PathBuf, Kind)> {
    let mut out = vec![("Home".to_string(), home.to_path_buf(), Kind::Home)];
    if mounted(SHARE) {
        out.push(("Shared".to_string(), SHARE.into(), Kind::Shared));
    }
    out.push(("Computer".to_string(), "/".into(), Kind::Computer));
    out
}

/// Whether /proc/mounts lists a file system at `path`, its second field.
fn mounted(path: &str) -> bool {
    std::fs::read("/proc/mounts").is_ok_and(|table| {
        table.split(|&b| b == b'\n').any(|line| line.split(|&b| b == b' ').nth(1) == Some(path.as_bytes()))
    })
}
