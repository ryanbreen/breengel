//! What BreenGL asks of a system, and macOS's answer. It is the only crate of the workspace with unsafe
//! code. `docs/backends.md` describes every part, and what each is on another system.
//!
//! A library names this crate `breengel_system`, and the workspace chooses which system's it is: this
//! one, or `breenix/system`, where the same names are Breenix's own calls.

mod basic;
pub mod input;
mod shared {
    pub mod counting;
    pub mod font_file;
    pub mod memory;
    pub mod more;
    pub mod open;
    pub mod slot;
    pub mod tree_page;
}
mod window_abi;

#[cfg(target_os = "macos")]
#[path = "mac/mod.rs"]
mod host;

#[cfg(not(target_os = "macos"))]
compile_error!("This crate is macOS's. Breenix has breenix/system, and docs/backends.md says what another system needs.");

pub use basic::{errno, error, io, process, time, types};
pub use host::{clipboard, desktop, drag, folders, fonts, gpu, image, local_time, ui_clock, window};
pub use shared::{counting, memory, slot, tree_page};
