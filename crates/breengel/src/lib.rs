//! Breengel — Breenix Graphical Environment Library
//!
//! Client library for GUI applications on Breenix. Apps create windows via
//! Breengel, draw into GPU surfaces, and receive input events from BWM.
//!
//! # Architecture
//!
//! ```text
//! ┌──────────┐  ┌──────────┐  ┌──────────┐
//! │  bterm   │  │  bcheck  │  │  bounce  │   ← GUI apps (Breengel clients)
//! └────┬─────┘  └────┬─────┘  └────┬─────┘
//!      │             │             │
//!      └─────────────┼─────────────┘
//!                    │
//!              ┌─────┴─────┐
//!              │  Breengel │   ← This library
//!              └─────┬─────┘
//!                    │
//!         ┌──────────┼──────────┐
//!         │          │          │
//!    ┌────┴────┐ ┌───┴───┐ ┌───┴───┐
//!    │libbreenix│ │libgfx │ │libbui │
//!    │(syscalls)│ │(draw) │ │(widg.)│
//!    └─────────┘ └───────┘ └───────┘
//! ```
//!
//! # Quick Start
//!
//! An app implements `app::App` and hands itself to `app::run`, which owns the window, the
//! events, and the frames; `app` has an example, and `crates/example` is a whole program.
//! `Window` is the layer below, for a program that needs its own loop.
#![forbid(unsafe_code)]

mod window;
mod spoken;
mod tree_commit;
mod event;
mod clipboard;
mod cover;
pub mod app;
pub mod clock;
pub mod drag;
pub mod timer;
pub mod folders;
#[cfg(target_os = "macos")]
pub mod helper;
pub mod job;
pub mod local_time;
pub mod font;
pub mod look;
pub mod pace;
pub mod tree;
pub mod tree_page;

pub use window::Window;
pub use event::{buttons, keys, Act, Delivered, Event, Modifiers, Phase};
/// What is the system's own, for a program that needs more of it than this crate passes on.
pub use breengel_system as system;
pub use window::{Acquired, Committed, Handled};
pub use font::FontConfig;
pub use libgfx::ttf_font::CachedFont;
pub use libgfx::color::Color;
pub use libbui::widget::tab_bar::TabBar;
pub use libbui::{InputState, Rect, Theme};

/// GPU window drawing over opaque target handles.
pub use libgfx::surface::Surface;
