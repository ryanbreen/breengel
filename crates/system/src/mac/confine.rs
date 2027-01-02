//! Shut this process off from files, the network, and other programs, for good.
//!
//! Three parts of macOS do it together:
//!
//! - The App Sandbox is asked for when a program is signed, and holds from its first instruction: no network without
//!   an entitlement for it, and no file but the system's own, and those of the program's container.
//! - The limits of `setrlimit`(2) close what the sandbox leaves open: a process that may have no descriptor opens no
//!   file and no socket, and only the superuser raises a limit again. What was open before stays so.
//! - Every service of the system, such as the clipboard, the window server, and the one that opens an address, is
//!   another program that is reached by a right to send to its Mach port. A process finds them with one such right,
//!   its bootstrap port, which the system hands to each. Here it is given back, with every other right to send that
//!   may lead to a program. No service hands out another.
//!
//! A right is judged by what it leads to. The process keeps those to itself, to its own threads, and to three kinds of
//! objects in the kernel behind which there is no program: semaphores, which its threads wait on, clocks, and the
//! vouchers that say for whom a thread works. So the threads that it has go on, wait, wake each other, and end.
//! Whether a semaphore is the process's own cannot be told. Each is kept, so one that another program had sent it
//! would be too, and the two could go on waking each other with it. Anything else that the kernel does not name is
//! taken for the way to a service, and given back.
//!
//! Two of a task's ports cannot be given back: `task_set_special_port` refuses, and `posix_spawn` starts no program
//! without them. One is the host's, which leads to the drivers in the kernel, as far as the sandbox lets a program
//! open them. The other belongs to the system's own guard of who may take hold of a task. So `shut_off` says
//! `Open::Drivers` where all else is shut, and `Ok` only on a system that takes those two as well.
//!
//! `sandbox_init`(3) did this in one call, from within. It has been deprecated since macOS 10.8, and its manual
//! page says that a program built with the macOS 27 SDK or a later one is ended when it makes that call.

use super::objc::{pool, string, Id};
use crate::{errno::Errno, process::Open};
use core::ffi::c_void;

#[link(name = "Security", kind = "framework")]
unsafe extern "C" {
    static kSecCodeInfoEntitlementsDict: Id;
    fn SecTaskCreateFromSelf(allocator: *const c_void) -> *mut c_void;
    fn SecTaskCopyValueForEntitlement(task: *mut c_void, name: Id, error: *mut *mut c_void) -> *mut c_void;
    fn SecCodeCopySelf(flags: u32, code: *mut *mut c_void) -> i32;
    fn SecCodeCopySigningInformation(code: *mut c_void, flags: u32, information: *mut *mut c_void) -> i32;
}
#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    static kCFBooleanTrue: *const c_void;
    fn CFRelease(object: *mut c_void);
    fn CFDictionaryGetValue(dictionary: *const c_void, key: *const c_void) -> *const c_void;
    fn CFDictionaryGetCount(dictionary: *const c_void) -> isize;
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

// From `mach/mach_init.h`, `mach/task.h`, `mach/mach_port.h`, and `mach/mach_vm.h`. A port's name is 32 bits wide.
unsafe extern "C" {
    static mach_task_self_: u32;
    static mut bootstrap_port: u32;
    fn task_set_special_port(task: u32, which: i32, port: u32) -> i32;
    fn task_get_special_port(task: u32, which: i32, port: *mut u32) -> i32;
    fn task_set_exception_ports(task: u32, mask: u32, port: u32, behavior: i32, flavor: i32) -> i32;
    fn mach_ports_register(task: u32, ports: *const u32, count: u32) -> i32;
    fn task_threads(task: u32, threads: *mut *mut u32, count: *mut u32) -> i32;
    fn mach_port_names(task: u32, names: *mut *mut u32, count: *mut u32, kinds: *mut *mut u32, kind_count: *mut u32) -> i32;
    fn mach_port_mod_refs(task: u32, name: u32, right: u32, by: i32) -> i32;
    fn mach_port_kobject(task: u32, name: u32, kind: *mut u32, address: *mut u64) -> i32;
    fn mach_port_get_refs(task: u32, name: u32, right: u32, refs: *mut u32) -> i32;
    fn mach_port_deallocate(task: u32, name: u32) -> i32;
    fn mach_vm_deallocate(task: u32, address: u64, size: u64) -> i32;
}
// From `mach/task_special_ports.h`, with what a debugger sets.
const HOST: i32 = 2;
const BOOTSTRAP: i32 = 4;
const GUARD: i32 = 9;
const DEBUG: i32 = 10;
/// From `mach/exception_types.h`: all that a debugger or a reporter of crashes may ask to be sent.
const EXCEPTIONS: u32 = 0x1ffe;
/// The rights to send, and to send once, as `mach_port_mod_refs` takes them, and as `mach_port_names` reports them.
const SEND: [(u32, u32); 2] = [(0, 1 << 16), (2, 1 << 18)];
/// From `mach_debug/ipc_info.h`, what a right may lead to and stay: a semaphore, a clock, and a voucher.
const KEPT: [u32; 3] = [23, 25, 37];
/// From `mach/kern_return.h`: there is nothing of that name, or no right that leads anywhere.
const NAMELESS: [i32; 2] = [15, 17];

/// From here on this process opens no file, no folder, and no socket, starts no other process, and reaches no service
/// of the system. Descriptors that are open go on working, and so does memory. Nothing undoes it.
///
/// macOS has no way to shut everything, so this says `Open::Drivers` there when it did all that can be done.
/// `Open::All(EPERM)` is for a program that is not in the App Sandbox, or that was signed with any other right:
/// `breengel-bundle --helper` signs one as it must be.
///
/// A framework that needs a service may end the process after this call: AppKit, Metal, and Launch Services do.
pub fn shut_off() -> Result<(), Open> {
    if !sandboxed() {
        return Err(Open::All(Errno::EPERM));
    }
    for which in LIMITS {
        let (none, mut is) = (Limit { now: 0, most: 0 }, Limit { now: 1, most: 1 });
        // SAFETY: both are C's `struct rlimit`, and live through the calls.
        let done = unsafe { setrlimit(which, &none) == 0 && getrlimit(which, &mut is) == 0 };
        if !done || is != none {
            return Err(Open::Some);
        }
    }
    if !give_up_ports() {
        return Err(Open::Some);
    }
    if [HOST, GUARD].into_iter().all(gone) { Ok(()) } else { Err(Open::Drivers) }
}

/// Whether the kernel no longer has this port for the process.
fn gone(which: i32) -> bool {
    let mut port = 1;
    // SAFETY: as its header has it. The right that comes with the name is given back.
    unsafe {
        let code = task_get_special_port(mach_task_self_, which, &mut port);
        if code == 0 && port != 0 {
            mach_port_deallocate(mach_task_self_, port);
        }
        code == 0 && port == 0
    }
}

/// Give back every right to send to another program. False if one stays.
fn give_up_ports() -> bool {
    // SAFETY: each call is made as its header has it. What the C library and its threads go on using is not among
    // `others`. Who has one of those names asks a service by it, which is refused from here on.
    unsafe {
        let task = mach_task_self_;
        bootstrap_port = 0;
        let given = task_set_special_port(task, BOOTSTRAP, 0) == 0
            && task_set_special_port(task, DEBUG, 0) == 0
            && mach_ports_register(task, core::ptr::null(), 0) == 0
            && task_set_exception_ports(task, EXCEPTIONS, 0, 1, 5) == 0;
        if !given {
            return false;
        }
        let mut left = 1;
        // A thread of a framework's may be about to take one in, so it is done until there is nothing to do.
        for _ in 0..16 {
            let Some(found) = others(task) else { return false };
            left = found.len();
            if left == 0 {
                break;
            }
            for (name, right) in found {
                let mut refs = 0;
                if mach_port_get_refs(task, name, right, &mut refs) == 0 {
                    mach_port_mod_refs(task, name, right, -(refs as i32));
                }
            }
        }
        left == 0 && gone(BOOTSTRAP) && gone(DEBUG)
    }
}

/// The names of the rights to send that this process has and that may lead to another program.
fn others(task: u32) -> Option<Vec<(u32, u32)>> {
    /// What the kernel made for the caller, and a copy of it.
    unsafe fn take(task: u32, at: *mut u32, count: u32) -> Vec<u32> {
        if at.is_null() {
            return Vec::new();
        }
        // SAFETY: the caller has just got both from the kernel, which made the pages for it.
        unsafe {
            let all = core::slice::from_raw_parts(at, count as usize).to_vec();
            mach_vm_deallocate(task, at as u64, u64::from(count) * 4);
            all
        }
    }
    // SAFETY: as their headers have them. What comes back is copied and given back once.
    unsafe {
        // The names come first: a thread that has one among them is running, or gave it back when it ended, and a
        // thread that starts after this has none.
        let (mut names, mut kinds, mut count, mut more) = (core::ptr::null_mut(), core::ptr::null_mut(), 0, 0);
        if mach_port_names(task, &mut names, &mut count, &mut kinds, &mut more) != 0 {
            return None;
        }
        let (names, kinds) = (take(task, names, count), take(task, kinds, more));
        let mut at = core::ptr::null_mut();
        if task_threads(task, &mut at, &mut count) != 0 {
            return None;
        }
        let mut own = take(task, at, count);
        for thread in &own {
            mach_port_deallocate(task, *thread);
        }
        own.push(task);
        let foreign = |name: u32| {
            let (mut kind, mut address) = (0, 0);
            match mach_port_kobject(task, name, &mut kind, &mut address) {
                0 => !KEPT.contains(&kind),
                code => !NAMELESS.contains(&code),
            }
        };
        let rights = |(name, kind): (u32, u32)| SEND.into_iter().filter(move |right| kind & right.1 != 0).map(move |right| (name, right.0));
        // With the right to receive at the same port, what is sent comes back to this process.
        Some(names.into_iter().zip(kinds).filter(|(name, kind)| kind & 1 << 17 == 0 && !own.contains(name)).flat_map(rights).filter(|(name, _)| foreign(*name)).collect())
    }
}

/// Whether this process is in the App Sandbox, and was signed with no other right.
///
/// The kernel says the first, of the process as it runs. Of the second the kernel would have to be asked right by
/// right, so that is read from the signature itself.
fn sandboxed() -> bool {
    const SANDBOX: &str = "com.apple.security.app-sandbox";
    // SAFETY: each object is given up once, after its last use. A string of Foundation's is one of Core
    // Foundation's too, and the two values of a boolean are two objects, which live as long as the process.
    pool(|| unsafe {
        let task = SecTaskCreateFromSelf(core::ptr::null());
        if task.is_null() {
            return false;
        }
        let value = SecTaskCopyValueForEntitlement(task, string(SANDBOX), core::ptr::null_mut());
        let runs = core::ptr::eq(value, kCFBooleanTrue);
        if !value.is_null() {
            CFRelease(value);
        }
        CFRelease(task);
        let (mut code, mut all) = (core::ptr::null_mut(), core::ptr::null_mut());
        if !runs || SecCodeCopySelf(0, &mut code) != 0 {
            return false;
        }
        // `kSecCSRequirementInformation`, which the entitlements come with.
        let read = SecCodeCopySigningInformation(code, 1 << 2, &mut all) == 0;
        CFRelease(code);
        if !read || all.is_null() {
            return false;
        }
        let rights = CFDictionaryGetValue(all, kSecCodeInfoEntitlementsDict.cast());
        let only = !rights.is_null()
            && CFDictionaryGetCount(rights) == 1
            && core::ptr::eq(CFDictionaryGetValue(rights, string(SANDBOX).cast()), kCFBooleanTrue);
        CFRelease(all);
        only
    })
}
