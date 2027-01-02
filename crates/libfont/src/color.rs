//! What a glyph of several colors consists of, for whoever draws it: fills that are put down one after the other, or a
//! picture. Places are in the font's units, with y up.

use alloc::vec::Vec;

use crate::path::Path;

/// A color with alpha, not premultiplied: red, green, blue, and alpha.
pub type Color = [u8; 4];

/// A color at a place of a gradient, where 0 is its beginning and 1 its end.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stop {
    pub at: f32,
    pub color: Color,
}

/// What a gradient does outside of its stops.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Extend {
    #[default]
    Pad,
    Repeat,
    Reflect,
}

/// What a path is filled with. The stops of a gradient are in order, and there is one at least.
#[derive(Clone, Debug, PartialEq)]
pub enum Paint {
    Color(Color),
    Linear { from: [f32; 2], to: [f32; 2], stops: Vec<Stop>, extend: Extend },
    /// From one circle to another.
    Radial { from: ([f32; 2], f32), to: ([f32; 2], f32), stops: Vec<Stop>, extend: Extend },
    /// Round a point, against the clock. Places are in turns, and 0 is to the right.
    Sweep { center: [f32; 2], stops: Vec<Stop>, extend: Extend },
}

/// A step of drawing a glyph.
#[derive(Clone, Debug, PartialEq)]
pub enum Act {
    /// Fill a path, or everything. The matrix brings the paint to the font's units, as `Path::transform` takes it.
    Fill { path: Option<Path>, paint: Paint, matrix: [f32; 6] },
    /// What follows, up to the `End` of it, is drawn by itself first.
    Begin,
    /// It is put on what was there, in a blend mode by its number in the stream (docs/stream.md).
    End(u32),
    /// Of what was drawn since `Begin` only what is in the path stays.
    Keep(Path),
}

/// A glyph with colors of its own.
#[derive(Clone, Debug, PartialEq)]
pub enum Colored<'a> {
    /// Steps, and the box that holds all that they draw: left, bottom, right, and top.
    Acts(Vec<Act>, [f32; 4]),
    /// A picture as a PNG file, where its left bottom corner is, and how many of the font's units a pixel of it has.
    Picture { png: &'a [u8], left: f32, bottom: f32, scale: f32 },
}

/// Modes of `Act::End`.
pub mod mode {
    pub const OVER: u32 = 0;
    pub const PLUS: u32 = 16;
    /// What is there stays as far as what is put on it has alpha, or else goes that far.
    pub const KEEP: u32 = 17;
    pub const CUT: u32 = 18;
}
