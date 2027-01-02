//! BreenGL's drawing library (docs/breengel.md sections 2 to 8.2), drawing through BGL on
//! the GPU core (docs/stream.md). A `Surface` is a GPU render target; each
//! primitive computes its clipped geometry on the CPU and emits one or a few instances of a
//! profile pipeline (`solid`, `line`, `circle_fill`, `circle_outline`, `rounded_rect`,
//! `gradient_v`, `copy`, `copy_scaled`, `over`, `over_straight`, `bitmap_text`). Pixels reach
//! the CPU only through device readback. The CPU raster this replaced is `libgfx-ref`.

#![forbid(unsafe_code)]
#![no_std]

extern crate alloc;

pub use libgfx_pixel::{alpha, color};

pub mod bitmap_font;
pub mod blit;
mod colored;
mod device;
pub mod font;
pub mod diagnostics;
pub mod matrix;
pub mod paint;
mod plain;
mod price;
pub mod shapes;
pub mod stage;
pub mod surface;
pub mod symbols;
pub mod work;

pub mod ttf_font;
pub use ttf_font::{glyphs, smooth};
