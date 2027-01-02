//! The desktop's appearance: dark, unless its settings say `appearance=light`. Preferences has the
//! switch, and the compositor follows the same line.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant, SystemTime};

use crate::fonts::config_file;

/// The desktop's settings, under the configuration's root.
const SETTINGS: &str = "etc/bwm.conf";
/// How long the appearance is used before the file is looked at again.
const KEEP: Duration = Duration::from_millis(250);

struct Kept {
    looked: Instant,
    /// The date and the size of the file that was read.
    file: Option<(SystemTime, u64)>,
    dark: bool,
    /// How often it became another one.
    changes: u64,
}

static KEPT: Mutex<Option<Kept>> = Mutex::new(None);
/// Whether this program has one look, whatever the desktop's is.
static OWN: AtomicBool = AtomicBool::new(false);

/// Whether `settings` asks for a dark desktop. The first line with one of the two counts, as in the compositor.
fn asks_dark(settings: &str) -> bool {
    settings.lines().filter_map(|line| line.strip_prefix("appearance=")).find(|value| matches!(*value, "dark" | "light")) != Some("light")
}

fn read() -> bool {
    asks_dark(&std::fs::read_to_string(config_file(SETTINGS)).unwrap_or_default())
}

fn kept<T>(take: impl FnOnce(&Kept) -> T) -> T {
    let file = || std::fs::metadata(config_file(SETTINGS)).ok().and_then(|m| Some((m.modified().ok()?, m.len())));
    let mut kept = KEPT.lock().unwrap_or_else(PoisonError::into_inner);
    let kept = kept.get_or_insert_with(|| Kept { looked: Instant::now(), file: file(), dark: read(), changes: 0 });
    if kept.looked.elapsed() >= KEEP {
        kept.looked = Instant::now();
        let now = file();
        if now != kept.file {
            let dark = read();
            kept.changes += u64::from(dark != kept.dark);
            (kept.file, kept.dark) = (now, dark);
        }
    }
    take(kept)
}

/// Whether the desktop is a dark one, by what its settings said a quarter of a second ago at most.
pub fn dark() -> bool {
    kept(|kept| kept.dark)
}

/// Another number once the appearance is another one, for `window::read_events`.
pub(crate) fn changes() -> u64 {
    if OWN.load(Ordering::Relaxed) { 0 } else { kept(|kept| kept.changes) }
}

/// For a program that has one look: its windows do not hear of the desktop's appearance. The compositor
/// draws their frames, in the desktop's look.
pub fn keep_dark(_dark: bool) {
    OWN.store(true, Ordering::Relaxed);
}

#[test]
fn the_desktop_is_dark_unless_its_settings_say_light() {
    assert!(asks_dark("") && asks_dark("look=alt\n#appearance=light\n"));
    assert!(!asks_dark("clock.visible=true\nappearance=grey\nappearance=light\nappearance=dark\n"));
}
