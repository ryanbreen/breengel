//! The clock that frames, timers, and events share: nanoseconds since the machine started, which stand
//! still while it sleeps, as the times of AppKit's events do.

use core::sync::atomic::{AtomicU64, Ordering};

unsafe extern "C" {
    fn clock_gettime_nsec_np(clock: u32) -> u64;
}
const CLOCK_UPTIME_RAW: u32 = 8;

static READS: AtomicU64 = AtomicU64::new(0);

/// A time, and the step of a stepped clock that it belongs to, which is always 0 here.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Stamp {
    pub epoch: u64,
    pub now_ns: u64,
}

pub fn real_now_ns() -> u64 {
    READS.fetch_add(1, Ordering::Relaxed);
    // SAFETY: a call of the C library, with a clock that every macOS has.
    unsafe { clock_gettime_nsec_np(CLOCK_UPTIME_RAW) }
}
/// How often the real clock was read.
pub fn real_clock_reads() -> u64 {
    READS.load(Ordering::Relaxed)
}
pub fn now_ns() -> u64 {
    real_now_ns()
}
pub fn epoch() -> u64 {
    0
}
pub fn stamp() -> Stamp {
    Stamp { epoch: 0, now_ns: now_ns() }
}
/// Nanoseconds since 1970.
pub fn wall_ns() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |t| t.as_nanos() as u64)
}
/// Whether a test steps the clock. Breenix has such a clock, and macOS has none.
pub fn configured() -> bool {
    false
}

/// A window's part in a stepped clock: none is ever made here.
pub struct Participant(());
impl Participant {
    pub fn configured(_window: u64) -> Result<Option<Self>, String> {
        Ok(None)
    }
    pub fn accepted(&self, _stamp: Stamp) {}
    pub fn schedule(&self, _next_deadline_ns: u64, _animating: bool) {}
    pub fn page(&self) -> Page {
        Page(())
    }
}
pub struct Page(());
impl Page {
    pub fn wake_generation(&self) -> u32 {
        0
    }
    pub fn wait(&self, _generation: u32, _timeout_ns: u64) {}
}
