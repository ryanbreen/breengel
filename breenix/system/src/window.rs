//! Windows: system call 414, and what Breenix's compositor has of the rest.

use core::sync::atomic::Ordering;
use core::time::Duration;
use std::sync::{Mutex, PoisonError};

pub use crate::shared::more;
pub use libbreenix::window::*;
use libbreenix::{errno::Errno, error::Error};

/// The windows that have read events, each with the appearance that it was told of last.
static TOLD: Mutex<Vec<(u64, u64)>> = Mutex::new(Vec::new());

/// Whether the desktop has another appearance than the window `id` was told of.
fn has_news(id: u64) -> bool {
    let changes = crate::desktop::changes();
    let mut told = TOLD.lock().unwrap_or_else(PoisonError::into_inner);
    match told.iter_mut().find(|t| t.0 == id) {
        Some(t) => core::mem::replace(&mut t.1, changes) != changes,
        None => {
            told.push((id, changes));
            false
        }
    }
}

/// The kernel's events, and after them one of Breenix's own, which no compositor sends: the desktop became
/// a light or a dark one. A window that waits hears of it when its wait ends.
pub fn read_events(id: u64, out: &mut [abi::WindowEvent], block: bool, timeout_ns: u64) -> Result<usize, Error> {
    let read = libbreenix::window::read_events(id, out, block, timeout_ns);
    let n = match read {
        Ok(n) => n,
        Err(Error::Os(Errno::ETIMEDOUT)) => 0,
        Err(_) => return read,
    };
    if n == out.len() || !has_news(id) {
        return read;
    }
    out[n] = <abi::WindowEvent as abi::Plain>::ZERO;
    (out[n].kind, out[n].pressed) = (more::kind::APPEARANCE, crate::desktop::dark().into());
    Ok(n + 1)
}

/// The pages that a window's trees go to, one with each of its buffers, and the count of who reads
/// them.
pub struct Trees {
    pages: *mut u8,
    /// Bytes to a page.
    page: usize,
    buffers: usize,
    readers: abi::MapTree,
}

// SAFETY: the mappings belong to the process, and only this value writes to the pages.
unsafe impl Send for Trees {}

impl Trees {
    /// The pages of a window that `create` made, which the kernel keeps until the window is destroyed.
    pub fn of(window: &abi::Create) -> Result<Self, Error> {
        let readers = map_tree_readers(window.id)?;
        Ok(Self { pages: window.tree as *mut u8, page: window.tree_kib as usize * 1024, buffers: window.buffers as usize, readers })
    }

    /// How many readers the window's tree has.
    pub fn readers(&self) -> u64 {
        // SAFETY: the kernel's own page, aligned and readable until it is unmapped, which `drop` does.
        let state = unsafe { &*(self.readers.addr as *const abi::TreeReaderState) };
        state.readers.load(Ordering::Acquire)
    }

    /// The bytes of a page.
    pub fn page_len(&self) -> usize {
        self.page
    }

    /// The page that goes with `buffer`, which the caller has acquired.
    pub fn page(&mut self, buffer: u32) -> &mut [u8] {
        if buffer as usize >= self.buffers {
            return &mut [];
        }
        // SAFETY: a page of the mapping that CREATE made, which is as long as all of them. Nobody reads
        // or writes the page of a buffer from its ACQUIRE to its COMMIT.
        unsafe { core::slice::from_raw_parts_mut(self.pages.add(buffer as usize * self.page), self.page) }
    }
}

impl Drop for Trees {
    fn drop(&mut self) {
        let _ = libbreenix::memory::munmap(self.readers.addr as *mut u8, self.readers.len as usize);
    }
}

/// When to draw the frame after one that was drawn at `last`. The compositor does not tell its windows
/// when it shows the next picture.
pub fn next_frame_ns(_id: u64, last: u64) -> u64 {
    last.saturating_add(Duration::from_millis(16).as_nanos() as u64)
}

/// Device pixels to the logical unit, which is the same on the whole desktop.
pub fn scale(_id: u64) -> u32 {
    crate::gpu::current_mode().map_or(1, |mode| mode.scale)
}

/// Breenix has no touchpad that says more than a wheel does.
pub fn set_fine_scroll(_id: u64, _fine: bool) -> Result<(), Error> {
    Err(Errno::ENOSYS.into())
}

/// Breenix has no input methods, which would open their windows there.
pub fn set_caret(_id: u64, _caret: abi::Rect) -> Result<(), Error> {
    Ok(())
}

/// Breenix's compositor has its own shortcuts before the windows get a key, and no menus after them.
pub fn leave(_serial: u64) {}

/// Whether the system shows a window's menus. Here the program draws them in its window.
pub const HAS_MENUS: bool = false;

/// Nothing to do: `HAS_MENUS` is false.
pub fn set_menus(_id: u64, _menus: Vec<more::MenuList>) -> Result<(), Error> {
    Ok(())
}

/// Nothing to do: a window's trees are in its pages (`Trees`).
pub fn show_tree(_id: u64, _elements: Vec<more::Element>) -> Result<(), Error> {
    Ok(())
}

/// The compositor asks a window to close, and waits for no answer.
pub fn stay() {}

/// The compositor does not take this from a program: the user fills the screen with a window.
pub fn set_full_screen(_id: u64, _full: bool) -> Result<(), Error> {
    Err(Errno::ENOSYS.into())
}
