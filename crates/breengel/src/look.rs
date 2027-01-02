//! The look that a program's widgets draw with: the one that the desktop's settings name, or the one
//! that goes with the system's appearance.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, PoisonError};

use breengel_system::{desktop, fonts};
use libbui::Theme;

/// The look that `settings` names.
fn named(settings: &str) -> Option<&str> {
    settings.lines().find_map(|line| line.strip_prefix("look="))
}

static KEPT: AtomicBool = AtomicBool::new(false);
/// The appearance that the look was chosen for.
static FOR_DARK: Mutex<Option<bool>> = Mutex::new(None);

/// Whether the desktop is a dark one, whatever look its settings name.
pub fn dark() -> bool {
    desktop::dark()
}

/// Have the look `name`, a dark one or not, from now on, for a program that is made for one look. It
/// is called before the first window.
pub fn keep(name: &str, dark: bool) {
    KEPT.store(true, Ordering::Relaxed);
    Theme::select(name);
    desktop::keep_dark(dark);
}

/// Choose the look for this process, if it does not have the one of the system's appearance yet. A window
/// does this when it is made; an app that lays itself out by the look first calls it before then.
pub fn apply() {
    let dark = desktop::dark();
    let chosen = *FOR_DARK.lock().unwrap_or_else(PoisonError::into_inner);
    if chosen != Some(dark) {
        appearance(dark);
    }
}

/// Follow the system's appearance, unless the settings name a look. A name that is not known leaves
/// the look as it is.
pub(crate) fn appearance(dark: bool) {
    if KEPT.load(Ordering::Relaxed) {
        return;
    }
    *FOR_DARK.lock().unwrap_or_else(PoisonError::into_inner) = Some(dark);
    let settings = std::fs::read_to_string(fonts::config_file("etc/bwm.conf")).unwrap_or_default();
    Theme::select(named(&settings).unwrap_or(if dark { "current" } else { "light" }));
}
