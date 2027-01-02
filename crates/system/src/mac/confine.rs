//! Shut this process off from files, the network, and other programs, for good.
//!
//! Two parts of macOS do it together. The App Sandbox is asked for when a program is signed, and holds from its
//! first instruction: no network without an entitlement for it, and no file but the system's own, and those of the
//! program's container. The limits of `setrlimit`(2) then close what the sandbox leaves open: a process that may
//! have no descriptor opens no file and no socket, and only the superuser raises a limit again. What was open
//! before stays so.
//!
//! `sandbox_init`(3) did this in one call, from within. It has been deprecated since macOS 10.8, and its manual
//! page says that a program built with the macOS 27 SDK or a later one is ended when it makes that call.

use super::objc::{pool, string, Id};
use crate::{errno::Errno, error::Error};
use core::ffi::c_void;

#[link(name = "Security", kind = "framework")]
unsafe extern "C" {
    fn SecTaskCreateFromSelf(allocator: *const c_void) -> *mut c_void;
    fn SecTaskCopyValueForEntitlement(task: *mut c_void, name: Id, error: *mut *mut c_void) -> *mut c_void;
}
#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    static kCFBooleanTrue: *const c_void;
    fn CFRelease(object: *mut c_void);
}

#[repr(C)]
#[derive(Clone, Copy, PartialEq)]
struct Limit {
    now: u64,
    most: u64,
}
unsafe extern "C" {
    fn getrlimit(which: i32, limit: *mut Limit) -> i32;
    fn setrlimit(which: i32, limit: *const Limit) -> i32;
}
/// From `sys/resource.h`: the size of a core file, and the numbers of processes and of open files.
const LIMITS: [i32; 3] = [4, 7, 8];

/// From here on this process opens no file, no folder, and no socket, and starts no other process. Descriptors that
/// are open go on working, and so does memory. Nothing undoes it.
///
/// `EPERM` for a program that was not signed with the App Sandbox, or that was signed with a right to the network:
/// its limits alone would not hold, as other programs could do for it what it may not. Nothing has changed then.
/// `breengel-bundle --helper` signs one as it must be.
pub fn shut_off() -> Result<(), Error> {
    let right = |name| has(name).ok_or(Error::Os(Errno::EPERM));
    if !right("com.apple.security.app-sandbox")?
        || right("com.apple.security.network.client")?
        || right("com.apple.security.network.server")?
    {
        return Err(Errno::EPERM.into());
    }
    for which in LIMITS {
        let (none, mut is) = (Limit { now: 0, most: 0 }, Limit { now: 1, most: 1 });
        // SAFETY: both are C's `struct rlimit`, and live through the calls.
        let done = unsafe { setrlimit(which, &none) == 0 && getrlimit(which, &mut is) == 0 };
        if !done || is != none {
            return Err(Errno::EPERM.into());
        }
    }
    Ok(())
}

/// Whether this program's signature has an entitlement, with the value true. `None`: the system does not say.
fn has(name: &str) -> Option<bool> {
    // SAFETY: each object is given up once, after its last use. A string of Foundation's is one of Core
    // Foundation's too, and the two values of a boolean are two objects, which live as long as the process.
    pool(|| unsafe {
        let task = SecTaskCreateFromSelf(core::ptr::null());
        if task.is_null() {
            return None;
        }
        let value = SecTaskCopyValueForEntitlement(task, string(name), core::ptr::null_mut());
        let is = core::ptr::eq(value, kCFBooleanTrue);
        if !value.is_null() {
            CFRelease(value);
        }
        CFRelease(task);
        Some(is)
    })
}
