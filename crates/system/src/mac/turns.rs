//! The main thread, shared by turns.
//!
//! AppKit wants the main thread for itself: while the user resizes a window or holds a menu open, it
//! stays inside one call until that is over. A program of BreenGL has a loop of its own on the same
//! thread, and draws its frames from it, also while its window is resized. So AppKit runs on a second
//! stack, and the thread goes from one to the other: to AppKit when the program waits for events, and
//! back when one has come or the wait is over. Only one of the two runs at a time, and each goes on
//! where it stopped. Everything that AppKit asks of the thread stays as it is: it is the main one, and
//! only the stack is another.
//!
//! No call may leave its stack with an autorelease pool of its own open (`objc::pool`).

use core::cell::Cell;
use core::ffi::c_void;

// breengel_switch(save: *mut *mut u8, to: *mut u8): keep what a function may not change on this stack
// and its end in `save`, and go on where `to` was kept. A new stack begins at `breengel_begin`, which
// calls the function in x19.
core::arch::global_asm!(
    ".private_extern _breengel_switch",
    ".p2align 2",
    "_breengel_switch:",
    "sub sp, sp, #160",
    "stp x19, x20, [sp, #0]",
    "stp x21, x22, [sp, #16]",
    "stp x23, x24, [sp, #32]",
    "stp x25, x26, [sp, #48]",
    "stp x27, x28, [sp, #64]",
    "stp x29, x30, [sp, #80]",
    "stp d8, d9, [sp, #96]",
    "stp d10, d11, [sp, #112]",
    "stp d12, d13, [sp, #128]",
    "stp d14, d15, [sp, #144]",
    "mov x9, sp",
    "str x9, [x0]",
    "mov sp, x1",
    "ldp x19, x20, [sp, #0]",
    "ldp x21, x22, [sp, #16]",
    "ldp x23, x24, [sp, #32]",
    "ldp x25, x26, [sp, #48]",
    "ldp x27, x28, [sp, #64]",
    "ldp x29, x30, [sp, #80]",
    "ldp d8, d9, [sp, #96]",
    "ldp d10, d11, [sp, #112]",
    "ldp d12, d13, [sp, #128]",
    "ldp d14, d15, [sp, #144]",
    "add sp, sp, #160",
    "ret",
    ".private_extern _breengel_begin",
    ".p2align 2",
    "_breengel_begin:",
    "mov x29, xzr",
    "mov x30, xzr",
    "blr x19",
    "brk #1",
);

unsafe extern "C" {
    fn breengel_switch(save: *mut *mut u8, to: *mut u8);
    fn breengel_begin();
    fn mmap(address: *mut c_void, length: usize, protection: i32, flags: i32, fd: i32, offset: i64) -> *mut c_void;
    fn mprotect(address: *mut c_void, length: usize, protection: i32) -> i32;
    fn pthread_main_np() -> i32;
}

/// As much as the main thread's own stack has.
const STACK: usize = 8 << 20;
const PAGE: usize = 16 << 10;
const FRAME: usize = 160;

thread_local! {
    /// Where each stack was left: the program's, and AppKit's.
    static PROGRAM: Cell<*mut u8> = const { Cell::new(core::ptr::null_mut()) };
    static APPKIT: Cell<*mut u8> = const { Cell::new(core::ptr::null_mut()) };
    static ON_APPKIT: Cell<bool> = const { Cell::new(false) };
}

pub fn is_main_thread() -> bool {
    // SAFETY: no conditions.
    unsafe { pthread_main_np() == 1 }
}

/// Whether the running code is on AppKit's stack.
pub fn on_appkit() -> bool {
    ON_APPKIT.get()
}

/// Prepare AppKit's stack, where `run` begins with the first `to_appkit`. It never returns.
pub fn prepare(run: extern "C" fn() -> !) -> bool {
    const READ_WRITE: i32 = 1 | 2;
    const PRIVATE_ANONYMOUS: i32 = 0x0002 | 0x1000;
    // SAFETY: new memory. Its lowest page is closed, so that a stack that runs over stops there.
    let base = unsafe { mmap(core::ptr::null_mut(), STACK, READ_WRITE, PRIVATE_ANONYMOUS, -1, 0) };
    if base as isize == -1 {
        return false;
    }
    // SAFETY: the page is inside the memory, and the frame at its end, aligned to 16, is laid out as
    // `breengel_switch` keeps one: x19 is its first word, and x30, where it returns to, the twelfth.
    unsafe {
        mprotect(base, PAGE, 0);
        let frame = base.cast::<u8>().add(STACK - FRAME);
        frame.cast::<usize>().write(run as usize);
        frame.cast::<usize>().add(11).write(breengel_begin as *const () as usize);
        APPKIT.set(frame);
    }
    true
}

/// Let AppKit go on until it calls `to_program`.
pub fn to_appkit() {
    assert!(!on_appkit() && is_main_thread(), "events are taken on the main thread");
    ON_APPKIT.set(true);
    // SAFETY: APPKIT is where its stack was left, or its first frame. This stack is kept in PROGRAM,
    // whose cell stays where it is: the thread is the same.
    unsafe { breengel_switch(PROGRAM.with(Cell::as_ptr), APPKIT.get()) };
}

/// Let the program go on until it waits again.
pub fn to_program() {
    assert!(on_appkit(), "the program is running already");
    ON_APPKIT.set(false);
    // SAFETY: as above, the other way around: the program is in `to_appkit`.
    unsafe { breengel_switch(APPKIT.with(Cell::as_ptr), PROGRAM.get()) };
}

#[cfg(test)]
mod tests {
    use super::*;

    thread_local! { static LOG: std::cell::RefCell<Vec<i32>> = const { std::cell::RefCell::new(Vec::new()) } }

    extern "C" fn other() -> ! {
        for i in 0.. {
            LOG.with_borrow_mut(|log| log.push(i));
            // A deep frame, and numbers in registers that a switch must keep.
            let filled = core::hint::black_box([f64::from(i); 512]);
            to_program();
            assert_eq!(filled.iter().sum::<f64>(), f64::from(i) * 512.0);
        }
        unreachable!()
    }

    #[test]
    fn each_stack_goes_on_where_it_stopped() {
        if !is_main_thread() {
            // The test's own thread stands in for the main one.
            ON_APPKIT.set(false);
        }
        assert!(prepare(other));
        let half = core::hint::black_box(0.5);
        for i in 0..3 {
            ON_APPKIT.set(true);
            // SAFETY: as in `to_appkit`, whose check of the thread a test cannot pass.
            unsafe { breengel_switch(PROGRAM.with(Cell::as_ptr), APPKIT.get()) };
            LOG.with_borrow_mut(|log| log.push(10 + i));
            assert_eq!(half * 2.0, 1.0);
        }
        assert_eq!(LOG.with_borrow(Clone::clone), [0, 10, 1, 11, 2, 12]);
    }
}
