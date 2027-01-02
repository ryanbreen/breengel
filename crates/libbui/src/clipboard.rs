//! The desktop's clipboard, as the text fields use it. libbui does not talk to the compositor:
//! breengel connects the real one when an app opens its window, and a field's Command X, C, and
//! V go through it. Until one is connected, those keys have no effect.

use alloc::string::String;
use std::sync::RwLock;

pub trait Clipboard: Sync {
    /// The text on the clipboard, if it has any and this window may read it.
    fn get(&self) -> Option<String>;
    /// Replace what is on the clipboard. False when it was refused.
    fn set(&self, text: &str) -> bool;
}

static CONNECTED: RwLock<Option<&'static dyn Clipboard>> = RwLock::new(None);

/// Use `clipboard` for this process's text fields from now on.
pub fn connect(clipboard: &'static &'static dyn Clipboard) {
    *CONNECTED.write().unwrap_or_else(|e| e.into_inner()) = Some(*clipboard);
}

/// The one connected, for an app with a text of its own to edit.
pub fn connected() -> Option<&'static dyn Clipboard> {
    *CONNECTED.read().unwrap_or_else(|e| e.into_inner())
}
