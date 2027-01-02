//! The user's time zone, and whether a day has 24 hours or twice 12.

use core::ffi::{c_char, CStr};
use core::sync::atomic::{AtomicI64, AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use super::objc::{pool, string, text, Id, NIL};

/// C's `struct tm`.
#[repr(C)]
struct Parts {
    numbers: [i32; 9],
    offset: isize,
    zone: *const c_char,
}
unsafe extern "C" {
    fn localtime_r(time: *const i64, parts: *mut Parts) -> *mut Parts;
}

fn parts<R>(secs: i64, take: impl FnOnce(&Parts) -> R) -> Option<R> {
    let mut parts = Parts { numbers: [0; 9], offset: 0, zone: core::ptr::null() };
    // SAFETY: two places of the right types.
    let found = unsafe { localtime_r(&secs, &mut parts) };
    (!found.is_null()).then(|| take(&parts))
}

/// Seconds east of UTC at `secs` after the epoch.
pub fn offset(secs: i64) -> i64 {
    parts(secs, |p| p.offset as i64).unwrap_or(0)
}

/// The zone's short name then, as EST.
pub fn label(secs: i64) -> String {
    let name = |p: &Parts| {
        if p.zone.is_null() {
            return String::new();
        }
        // SAFETY: a C string of the C library's, which it keeps.
        unsafe { CStr::from_ptr(p.zone) }.to_string_lossy().into_owned()
    };
    parts(secs, name).unwrap_or_default()
}

/// Whether the user's times have 24 hours, read now.
pub fn read_hours_24() -> bool {
    pool(|| {
        let locale = msg![class!("NSLocale"), "currentLocale"; Id];
        // "j" is the hour as the user writes it: with "a", for AM and PM, or without.
        let hour = msg![class!("NSDateFormatter"), "dateFormatFromTemplate:options:locale:", string("j"), 0usize, locale; Id];
        hour != NIL && !text(hour).contains('a')
    })
}

/// The same, read at most ten seconds ago.
pub fn hours_24() -> bool {
    static KEPT: Mutex<Option<(Instant, bool)>> = Mutex::new(None);
    let mut kept = KEPT.lock().unwrap_or_else(|e| e.into_inner());
    match *kept {
        Some((read, hours)) if read.elapsed() < Duration::from_secs(10) => hours,
        _ => kept.insert((Instant::now(), read_hours_24())).1,
    }
}

/// Another number once the zone or the hours are others than at the call before.
pub fn changes() -> u64 {
    static LAST: AtomicI64 = AtomicI64::new(i64::MIN);
    static COUNT: AtomicU64 = AtomicU64::new(0);
    let now = offset(super::ui_clock::wall_ns() as i64 / 1_000_000_000) * 2 + i64::from(hours_24());
    let before = LAST.swap(now, Ordering::Relaxed);
    if before != now && before != i64::MIN {
        COUNT.fetch_add(1, Ordering::Relaxed);
    }
    COUNT.load(Ordering::Relaxed)
}
