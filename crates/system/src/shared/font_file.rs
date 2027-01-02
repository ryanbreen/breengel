//! A font of the system's, as `fonts::holding` names it and `fonts::open` reads it.

use std::path::PathBuf;
use std::sync::Arc;

/// Where a font is: its file, and its PostScript name, which says which one of a collection it is. Where the name is empty it is the first.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct FontFile {
    pub path: PathBuf,
    pub name: String,
}

/// The bytes of a file, which stay as they are for as long as somebody holds them.
pub type FontBytes = Arc<dyn AsRef<[u8]> + Send + Sync>;
