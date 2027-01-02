//! Core Foundation's run loop: when AppKit may give the thread back, and what wakes it.

use core::ffi::c_void;

type Ref = *mut c_void;

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    static kCFRunLoopCommonModes: Ref;
    static kCFRunLoopDefaultMode: Ref;
    fn CFRunLoopGetMain() -> Ref;
    fn CFRunLoopObserverCreate(allocator: Ref, activities: usize, repeats: u8, order: isize, call: extern "C" fn(Ref, usize, Ref), context: Ref) -> Ref;
    fn CFRunLoopAddObserver(run_loop: Ref, observer: Ref, mode: Ref);
    fn CFRunLoopTimerCreate(allocator: Ref, first: f64, every: f64, flags: usize, order: isize, call: extern "C" fn(Ref, Ref), context: Ref) -> Ref;
    fn CFRunLoopAddTimer(run_loop: Ref, timer: Ref, mode: Ref);
    fn CFRunLoopTimerSetNextFireDate(timer: Ref, date: f64);
    fn CFRunLoopAddSource(run_loop: Ref, source: Ref, mode: Ref);
    fn CFAbsoluteTimeGetCurrent() -> f64;
    fn CFFileDescriptorCreate(allocator: Ref, fd: i32, close: u8, call: extern "C" fn(Ref, usize, Ref), context: Ref) -> Ref;
    fn CFFileDescriptorCreateRunLoopSource(allocator: Ref, descriptor: Ref, order: isize) -> Ref;
    fn CFFileDescriptorEnableCallBacks(descriptor: Ref, kinds: usize);
    fn CFFileDescriptorInvalidate(descriptor: Ref);
    fn CFRelease(object: Ref);
}

/// The names of the loop's modes, for AppKit. A name with the same letters is not enough: a display link
/// that gets one never ticks.
pub fn default_mode() -> super::objc::Id {
    // SAFETY: a constant of the framework.
    unsafe { kCFRunLoopDefaultMode.cast() }
}
pub fn common_modes() -> super::objc::Id {
    // SAFETY: as above.
    unsafe { kCFRunLoopCommonModes.cast() }
}

const NONE: Ref = core::ptr::null_mut();
/// So far away that it does not come.
const NEVER: f64 = 1e12;

/// A timer of the main run loop, which fires in every mode: also while a menu is open.
pub struct Alarm(Ref);
impl Alarm {
    /// Call `before_sleep` whenever the loop has nothing more to do, and make a timer that only wakes it.
    pub fn install(before_sleep: extern "C" fn(*mut c_void, usize, *mut c_void)) -> Self {
        extern "C" fn rang(_: Ref, _: Ref) {}
        const BEFORE_WAITING: usize = 1 << 5;
        // SAFETY: new objects with functions of the right types, which the loop keeps for good.
        unsafe {
            let observer = CFRunLoopObserverCreate(NONE, BEFORE_WAITING, 1, 0, before_sleep, NONE);
            CFRunLoopAddObserver(CFRunLoopGetMain(), observer, kCFRunLoopCommonModes);
            let timer = CFRunLoopTimerCreate(NONE, NEVER, NEVER, 0, 0, rang, NONE);
            CFRunLoopAddTimer(CFRunLoopGetMain(), timer, kCFRunLoopCommonModes);
            Self(timer)
        }
    }
    /// Wake the loop after `ns`, or not at all.
    pub fn set(&self, ns: Option<u64>) {
        // SAFETY: the timer made above.
        unsafe { CFRunLoopTimerSetNextFireDate(self.0, ns.map_or(NEVER, |ns| CFAbsoluteTimeGetCurrent() + ns as f64 / 1e9)) };
    }
}

/// A descriptor that wakes the main run loop, once, when it can be read or written.
pub struct Watched(Ref);
impl Watched {
    pub fn new(fd: i32, read: bool, write: bool) -> Option<Self> {
        extern "C" fn ready(_: Ref, _: usize, _: Ref) {}
        // SAFETY: a descriptor of the caller's, which stays its own. The source lives in the loop until
        // the descriptor is invalidated below.
        unsafe {
            let descriptor = CFFileDescriptorCreate(NONE, fd, 0, ready, NONE);
            if descriptor.is_null() {
                return None;
            }
            CFFileDescriptorEnableCallBacks(descriptor, usize::from(read) | usize::from(write) << 1);
            let source = CFFileDescriptorCreateRunLoopSource(NONE, descriptor, 0);
            if !source.is_null() {
                CFRunLoopAddSource(CFRunLoopGetMain(), source, kCFRunLoopCommonModes);
                CFRelease(source);
            }
            Some(Self(descriptor))
        }
    }
}
impl Drop for Watched {
    fn drop(&mut self) {
        // SAFETY: made in `new`, and let go of once.
        unsafe {
            CFFileDescriptorInvalidate(self.0);
            CFRelease(self.0);
        }
    }
}
