//! libbui — Breenix UI Widget Toolkit
//!
//! Lightweight retained-mode widget library for Breenix graphical applications.
//! Widgets are standalone structs with `update()` and `draw()` methods.
//! Drawing logic uses `FrameBuf`; semantic nodes share the BreenGL tree codec.

#![forbid(unsafe_code)]
#![no_std]

extern crate alloc;
extern crate std;

pub mod clipboard;
pub mod clock;
pub mod drag;
pub mod focus;
pub mod input;
pub mod layout;
pub mod pointer;
pub mod rect;
pub mod secret_field;
pub mod shortcut;
pub mod text;
pub mod theme;
pub mod tree;
pub mod widget;

pub use input::{InputState, Key, KeyInput, Pad, WidgetEvent};
pub use rect::Rect;
pub use theme::Theme;

pub mod drawing;
