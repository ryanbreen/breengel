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

/// The fonts that Breenix comes with for letters that others lack, the plainest first. The last has the
/// pictures in color.
const WIDE: [&str; 5] = ["DejaVuSans", "NotoSans-Regular", "NotoSansMath-Regular", "NotoSansCJK-Regular", "NotoColorEmoji-Regular"];

/// The fonts that may show `text`: the widest, and then all others in the folder in the order of their
/// names. A text with the mark for a picture gets the font of pictures first.
pub fn holding(text: &str) -> Vec<FontFile> {
    let pictures = text.contains('\u{fe0f}');
    let place = |f: &FontFile| {
        let name = f.path.file_stem().unwrap_or_default();
        let at = WIDE.iter().position(|wide| name == *wide).unwrap_or(WIDE.len());
        if pictures && at == WIDE.len() - 1 { 0 } else { at + 1 }
    };
    let mut all: Vec<FontFile> = std::fs::read_dir(FOLDER).into_iter().flatten().flatten().map(|f| FontFile { path: f.path(), name: String::new() }).collect();
    all.retain(|f| f.path.extension().is_some_and(|e| e == "ttf" || e == "otf" || e == "ttc"));
    all.sort_by(|a, b| place(a).cmp(&place(b)).then_with(|| a.path.cmp(&b.path)));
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
