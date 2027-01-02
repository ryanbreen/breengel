//! A value that one thread of one process uses at a time, in a static.
//!
//! A process may fork. What a graphics device gave out belongs to the process that asked for it, so
//! the child must not touch the parent's value, which another thread may have been changing when the
//! fork came. The lock's word holds the process's number, also while nobody holds the lock, and a
//! process that finds another's number there starts from a new value.

use core::cell::UnsafeCell;
use core::ops::{Deref, DerefMut};
use core::sync::atomic::{AtomicU64, Ordering};

pub struct Slot<T> {
    /// The process's number, times two, plus one while a thread holds the lock.
    owner: AtomicU64,
    value: UnsafeCell<T>,
}

// SAFETY: the value is reached only through `Held`, which exists once at a time.
unsafe impl<T: Send> Sync for Slot<T> {}

/// What a fork left of the parent's value.
pub enum Inherited<'a, T> {
    /// No thread was using it: it may be read, and is never dropped.
    Whole(&'a T),
    /// A thread of the parent was changing it.
    Broken,
}

/// The lock, and the value behind it.
pub struct Held<'a, T> {
    slot: &'a Slot<T>,
    process: u64,
}

impl<T> Slot<T> {
    pub const fn new(value: T) -> Self {
        Self { owner: AtomicU64::new(0), value: UnsafeCell::new(value) }
    }

    /// Lock the value for the process numbered `process`. After a fork `renew` makes the child's.
    pub fn hold(&self, process: u64, renew: impl FnOnce(Inherited<'_, T>) -> T) -> Held<'_, T> {
        let before = acquire(&self.owner, process);
        let held = Held { slot: self, process };
        if before >> 1 != 0 && before >> 1 != process {
            // SAFETY: this thread holds the lock, and no other thread came through the fork. The
            // parent's value is read only if it was whole, and its bytes are replaced without a drop.
            unsafe {
                let value = self.value.get();
                let new = renew(if before & 1 == 0 { Inherited::Whole(&*value) } else { Inherited::Broken });
                value.write(new);
            }
        }
        held
    }
}

/// Take the lock in `owner`, and return the word that was there.
fn acquire(owner: &AtomicU64, process: u64) -> u64 {
    let mut seen = owner.load(Ordering::Relaxed);
    loop {
        if seen & 1 == 0 || seen >> 1 != process {
            match owner.compare_exchange_weak(seen, process << 1 | 1, Ordering::Acquire, Ordering::Relaxed) {
                Ok(before) => return before,
                Err(next) => seen = next,
            }
        } else {
            // The holder may be asleep in the system: let it go on.
            std::thread::yield_now();
            seen = owner.load(Ordering::Relaxed);
        }
    }
}

impl<T> Deref for Held<'_, T> {
    type Target = T;
    fn deref(&self) -> &T {
        // SAFETY: this is the one `Held`.
        unsafe { &*self.slot.value.get() }
    }
}
impl<T> DerefMut for Held<'_, T> {
    fn deref_mut(&mut self) -> &mut T {
        // SAFETY: this is the one `Held`, and it is borrowed for writing.
        unsafe { &mut *self.slot.value.get() }
    }
}
impl<T> Drop for Held<'_, T> {
    fn drop(&mut self) {
        self.slot.owner.store(self.process << 1, Ordering::Release);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_process_never_takes_over_another_s_value() {
        let slot = Slot::new(vec![1]);
        slot.hold(41, |_| unreachable!("nobody had it")).push(2);
        assert_eq!(*slot.hold(41, |_| unreachable!("the same process")), [1, 2]);
        // A fork while nobody held the lock: the child may copy what it needs.
        let child = slot.hold(42, |old| match old {
            Inherited::Whole(old) => vec![old.len()],
            Inherited::Broken => unreachable!("nobody held it"),
        });
        assert_eq!(*child, [2]);
        // A fork while a thread held it: the child waits for nobody, and starts anew.
        core::mem::forget(child);
        let orphan = slot.hold(43, |old| match old {
            Inherited::Whole(_) => unreachable!("a thread held it"),
            Inherited::Broken => Vec::new(),
        });
        assert!(orphan.is_empty());
    }
}
