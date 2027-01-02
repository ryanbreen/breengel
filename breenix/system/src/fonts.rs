//! The fonts that the system has, and where its settings are.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub use crate::shared::font_file::{FontBytes, FontFile};

const FOLDER: &str = "/usr/share/fonts";

/// The font of titles, labels, and text.
pub fn display() -> String {
    format!("{FOLDER}/DejaVuSans.ttf")
}

/// The font whose characters all have one width.
pub fn mono() -> String {
    format!("{FOLDER}/DejaVuSansMono.ttf")
}

/// The file of the font `name`, as `DejaVuSans-Bold`.
pub fn named(name: &str) -> Option<PathBuf> {
    let file = PathBuf::from(format!("{FOLDER}/{name}.ttf"));
    (!name.contains('/') && file.is_file()).then_some(file)
}

/// The fonts that may show `text`: all in the folder, in the order of their names.
pub fn holding(_text: &str) -> Vec<FontFile> {
    let mut all: Vec<FontFile> = std::fs::read_dir(FOLDER).into_iter().flatten().flatten().map(|f| FontFile { path: f.path(), name: String::new() }).collect();
    all.retain(|f| f.path.extension().is_some_and(|e| e == "ttf" || e == "otf" || e == "ttc"));
    all.sort_by(|a, b| a.path.cmp(&b.path));
    all
}

/// The bytes of a font's file.
pub fn open(path: &Path) -> io::Result<FontBytes> {
    Ok(Arc::new(std::fs::read(path)?))
}

/// A file of the configuration that this session reads.
pub fn config_file(path: &str) -> PathBuf {
    std::env::var_os("BREENIX_CONFIG_ROOT").map_or_else(|| "/".into(), PathBuf::from).join(path)
}
