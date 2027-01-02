//! BreenGL's color value and the alpha formulas of docs/breengel.md section 2, shared
//! by the GPU drawing library (`libgfx`) and its CPU reference (`libgfx-ref`) so both name
//! one `Color` type. Arithmetic on single values only: no surface, no pixel loop.

#![forbid(unsafe_code)]
#![no_std]

pub mod alpha;
pub mod color;
