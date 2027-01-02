//! macOS on Apple silicon: Metal, AppKit, and the rest of Apple's public frameworks.

#[macro_use]
pub(crate) mod objc;
pub mod clipboard;
mod confine;
pub mod desktop;
pub mod drag;
pub mod folders;
pub mod fonts;
mod frames;
pub mod gpu;
pub mod image;
mod keying;
mod keys;
pub mod local_time;
mod menu;
mod queue;
mod runloop;
mod tree;
mod turns;
mod spawn;
pub mod ui_clock;
mod view;
pub mod window;

pub use confine::shut_off;
pub use spawn::{start, Child};
