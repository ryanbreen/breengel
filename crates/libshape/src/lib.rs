//! Text shaping: which glyphs of a font a text becomes, and where they go (docs/breengel.md section 27).
//!
//! A `Face` is one font of a file, TrueType or PostScript, alone or in a collection, at one place on its axes. A `Plan` is
//! how it shapes one script, and `Plan::shape` gives the glyphs of a text with their places, in the font's units. There is no
//! window and no device here, so a layout may ask for widths where it likes. A `Face` is drawn by `libgfx::glyphs`, which
//! takes whatever implements `libfont::path::Outlines`.
//!
//! It is written from the OpenType specification, Microsoft's pages on the shaping of each script, the Unicode Standard and its
//! data, and Apple's TrueType Reference Manual.
#![forbid(unsafe_code)]
#![no_std]
extern crate alloc;
#[cfg(feature = "std")]
extern crate std;

mod aat;
mod bidi;
mod cff;
mod clusters;
mod color;
mod data;
mod emoji;
mod face;
mod glyf;
mod indic;
mod layout;
mod pieces;
mod shape;
mod unicode;
mod vary;

/// A name of four letters, as fonts have them for tables, scripts, languages, features, and axes.
pub type Tag = [u8; 4];

/// What `read` gives. What a font says is never trusted, and no panic is known that one could cause; should there be one, it is
/// caught here, and what was asked for is missing. Nothing that `read` may leave half done is used after that.
fn guarded<T>(read: impl FnOnce() -> T) -> Option<T> {
    #[cfg(feature = "std")]
    return std::panic::catch_unwind(core::panic::AssertUnwindSafe(read)).ok();
    #[cfg(not(feature = "std"))]
    Some(read())
}

pub use bidi::{reorder, scripts, Levels, Run};
pub use emoji::emoji;
pub use face::{Face, FontError, Metrics};
pub use libfont::{color as colors, path};
pub use shape::{language, Feature, Glyph, Plan};
pub use unicode::{category, Script};
pub use vary::Axis;
