//! The language in which BreenGL tells a device what to draw: resources, a fixed catalog of pipelines,
//! and a stream of commands, each with whole-number operands. `docs/stream.md` says what every command
//! draws, to the pixel.
//!
//! Breenix's kernel takes the same stream, and checks it with this crate: it needs neither `std` nor, without the
//! feature `alloc`, an allocator. The words and their encoders are there either way, and the validator with the feature.
//! What is Breenix's own in the contract is a [`stream::Rules`] there.
#![no_std]
#![forbid(unsafe_code)]
#![cfg_attr(not(feature = "alloc"), allow(dead_code))]
#[cfg(feature = "alloc")]
extern crate alloc;

pub mod blend;
pub mod draw;
pub mod paint;
pub mod stream;

/// Refusals, as a call returns them, negated.
pub mod errno {
    pub const EPERM: i64 = 1;
    pub const EINTR: i64 = 4;
    pub const EIO: i64 = 5;
    pub const EAGAIN: i64 = 11;
    pub const ENOMEM: i64 = 12;
    pub const ENODEV: i64 = 19;
    pub const EINVAL: i64 = 22;
    pub const ETIMEDOUT: i64 = 110;
    /// The context is gone, and what it was still to do.
    pub const ESTALE: i64 = 116;
    /// More work in one stream than `limits` allow.
    pub const EDQUOT: i64 = 122;
}

/// What became of a submission.
pub mod fence_status {
    pub const OK: u32 = 0;
    pub const DEVICE_ERROR: u32 = 1;
    pub const DEVICE_HUNG: u32 = 2;
    pub const DEVICE_RESET: u32 = 3;
}

/// The pixels of a target or a texture.
pub mod format {
    pub const B8G8R8A8: u32 = 0;
    pub const R8G8B8A8: u32 = 1;
    /// One channel, read as red: coverage, and the rows of bitmap glyphs.
    pub const R8: u32 = 2;

    pub const fn bytes(format: u32) -> u32 {
        match format {
            B8G8R8A8 | R8G8B8A8 => 4,
            R8 => 1,
            _ => 0,
        }
    }
}

/// The catalog. There is no other way to draw.
pub mod pipeline {
    pub const SOLID: u32 = 0;
    pub const COPY: u32 = 1;
    pub const COPY_SCALED: u32 = 2;
    pub const NEAREST_SCALED: u32 = 3;
    pub const BOX_FILTER: u32 = 4;
    pub const OVER: u32 = 5;
    pub const OVER_STRAIGHT: u32 = 6;
    pub const COVERAGE: u32 = 7;
    pub const COVERAGE_SPANS: u32 = 8;
    pub const BITMAP_TEXT: u32 = 9;
    pub const LINE: u32 = 10;
    pub const CIRCLE_FILL: u32 = 11;
    pub const CIRCLE_OUTLINE: u32 = 12;
    pub const ROUNDED_RECT: u32 = 13;
    pub const GRADIENT_V: u32 = 14;
    pub const TRIANGLE: u32 = 15;
    /// Coverage and rectangles of a color with alpha, which leave the target's own alpha right.
    pub const COVERAGE_OVER: u32 = 16;
    pub const SOLID_OVER: u32 = 17;
    pub const COUNT: u32 = 18;

    /// The work of one pixel in `DRAW` and `DRAW_SAMPLED`, which take the plain pipelines.
    pub const fn steps(pipeline: u32) -> Option<u64> {
        match pipeline {
            SOLID | COPY => Some(1),
            _ => None,
        }
    }
    /// Whether it reads a texture.
    pub const fn samples(pipeline: u32) -> bool {
        matches!(pipeline, COPY | COPY_SCALED | NEAREST_SCALED | BOX_FILTER | OVER | OVER_STRAIGHT | COVERAGE | BITMAP_TEXT | COVERAGE_OVER)
    }
}

pub mod kind {
    pub const TARGET: u32 = 1;
    pub const TEXTURE: u32 = 2;
    pub const BUFFER: u32 = 3;
}

/// What one submission may ask, so that no stream holds the device for long.
///
/// Work is counted in steps: a pixel's by its pipeline (`draw::steps`), and on top of it the prices here,
/// which are for what a stream costs beside its pixels. `crates/system/tests/costs.rs` measures them.
pub mod limits {
    pub const DRAWS: u64 = 65_536;
    pub const INSTANCES: u64 = 1_048_576;
    pub const BUFFER_BYTES: u64 = 64 << 20;
    /// The buffers that one stream may name.
    pub const BUFFERS: usize = 64;
    /// Steps of work in a stream, all together.
    pub const WORK: u64 = 1 << 31;
    /// Steps of work in one pixel of one instance. A device gives up on a pixel that takes it too long.
    pub const PIXEL: u64 = 1 << 22;
    /// Steps for each command, and for each of its instances, also one that draws nothing.
    pub const COMMAND: u64 = 1 << 12;
    pub const INSTANCE: u64 = 1 << 8;
    /// Steps for each time that the device begins on a target: for a `CLEAR` of all of it, for a `COPY`, and
    /// for the first draw after either, or after a `BEGIN` of another target. Also for a blended draw that needs a
    /// copy of its own (`blend`), because a device that copies for it leaves the target and comes back.
    pub const PASS: u64 = 1 << 19;

    /// The pixels that a copy for a blended draw may take besides the draw's own, which are between its box and that
    /// of an earlier draw, and all of them in a stream.
    pub const COPY_BETWEEN: u64 = 1 << 16;
    pub const COPIES_BETWEEN: u64 = 1 << 24;
    pub const STREAM_BYTES: u64 = 80 << 20;
    /// The longest side of a target or a texture.
    pub const SIDE: u32 = 16_384;
}

/// The layout of the bytes given to an upload.
pub mod upload_source {
    pub const B8G8R8A8: u32 = 0;
    pub const R8G8B8A8: u32 = 1;
    pub const R8: u32 = 2;
    pub const B8G8R8: u32 = 3;
    pub const R8G8B8: u32 = 4;

    pub const fn bytes(source: u32) -> u32 {
        match source {
            B8G8R8A8 | R8G8B8A8 => 4,
            R8 => 1,
            B8G8R8 | R8G8B8 => 3,
            _ => 0,
        }
    }
    pub const fn fits(source: u32, kind: u32, format: u32) -> bool {
        match kind {
            super::kind::BUFFER => source == R8,
            super::kind::TEXTURE => match format {
                super::format::R8 => source == R8,
                super::format::B8G8R8A8 | super::format::R8G8B8A8 => matches!(source, B8G8R8A8 | R8G8B8A8 | B8G8R8 | R8G8B8),
                _ => false,
            },
            _ => false,
        }
    }
    /// A pixel's blue, green, red, and alpha.
    pub fn channels(source: u32, px: &[u8]) -> [u8; 4] {
        match source {
            B8G8R8A8 => [px[0], px[1], px[2], px[3]],
            R8G8B8A8 => [px[2], px[1], px[0], px[3]],
            B8G8R8 => [px[0], px[1], px[2], 255],
            R8G8B8 => [px[2], px[1], px[0], 255],
            _ => [0, 0, px[0], 255],
        }
    }
}

/// Why bytes are uploaded: a decoded picture or measured geometry, or a table built into the program.
pub mod purpose {
    pub const IMAGE: u32 = 1;
    pub const FIXTURE: u32 = 2;
}

/// The size of what a system says about a readback, which the library does not read.
pub mod record {
    pub const SIZE: usize = 1024;
}

/// A screen: its size in device pixels, and how many of them a logical unit has.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Mode {
    pub width: u32,
    pub height: u32,
    pub scale: u32,
}

/// The screens' modes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Modes {
    pub current: u32,
    pub count: u32,
    pub modes: [Mode; 8],
}

/// What an upload was refused for: the library reads nothing of it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Upload;

/// A submission's fence, or its refusal.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Submit {
    pub fence: u64,
    pub error_index: u32,
    pub error: u32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Wait {
    /// A `fence_status`.
    pub status: u32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Present {
    pub fence: u64,
}
