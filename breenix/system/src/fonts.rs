//! The fonts that the system has, and where its settings are.

use std::path::PathBuf;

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

/// A file of the configuration that this session reads.
pub fn config_file(path: &str) -> PathBuf {
    std::env::var_os("BREENIX_CONFIG_ROOT").map_or_else(|| "/".into(), PathBuf::from).join(path)
}
