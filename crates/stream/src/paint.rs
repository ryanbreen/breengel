//! The two commands that pages of text and pictures need beside the catalog: `PAINT`, one shape with a color, a
//! gradient, a picture, or a shadow in it, and `CLIP`, round and turned clips for everything that follows.
//! `docs/stream.md` has every formula. Numbers are 32-bit floats where a word is called one.

use crate::stream::SourceInfo;

/// `[PAINT, 8 + 4n + b, source, flags, texture_lo, texture_hi, n, b, (x0, y0, x1, y1) * n, block * b]`
pub const PAINT: u32 = 10;
pub const HEADER: usize = 8;
/// `[CLIP, 3 + 20n, n, shape * n]`: until the next `CLIP` or `BEGIN`, what is drawn is mixed with what was there by
/// the coverage of all `n` shapes.
pub const CLIP: u32 = 11;
/// The clips that hold at one time.
pub const CLIPS: usize = 8;

/// The words of a block.
pub mod block {
    /// A shape: the six numbers of a matrix from the middle of a pixel to the shape's own space, a box there (left,
    /// top, right, bottom), the radii of its corners (across and down, from the left top one clockwise), and the
    /// pixels in one unit across and down.
    pub const SHAPE: usize = 20;
    /// A second box with its radii, in the space of the first: what is inside it is left out (`flags::HOLE`).
    pub const HOLE: usize = SHAPE;
    /// The six numbers of a matrix from the middle of a pixel to the source's space.
    pub const MATRIX: usize = 32;
    /// 0 to 255, for all of the source.
    pub const OPACITY: usize = 38;
    /// The color, premultiplied.
    pub const COLOR: usize = 39;
    /// For a picture the texels that it may read, as left, top, right, and bottom, in whole numbers. For a shadow half
    /// the width and the height of its box, the radius of its corners, and 1 / (sigma * sqrt 2), as floats.
    pub const FROM: usize = 40;
    /// For a picture how many samples a pixel takes each way.
    pub const TAPS: usize = 44;
    /// For a gradient how many stops follow, and for a blur how many weights.
    pub const COUNT: usize = 45;
    pub const WORDS: usize = 46;
    /// A stop: its place, 1 / (its place - the last one's) or 0, and its color, premultiplied.
    pub const STOP: usize = 3;
}
pub const STOPS: usize = 64;
/// The weights of a blur are of the texel itself and of those on each side of it.
pub const WEIGHTS: usize = 33;
pub const TAPS: u32 = 8;

/// What fills the shape.
pub mod source {
    pub const COLOR: u32 = 0;
    pub const LINEAR: u32 = 1;
    pub const RADIAL: u32 = 2;
    pub const CONIC: u32 = 3;
    pub const PICTURE: u32 = 4;
    pub const SHADOW: u32 = 5;
    pub const BLUR: u32 = 6;
    pub const COUNT: u32 = 7;

    pub const fn samples(source: u32) -> bool {
        matches!(source, PICTURE | BLUR)
    }
    pub const fn stops(source: u32) -> bool {
        matches!(source, LINEAR | RADIAL | CONIC)
    }
}

pub mod flags {
    /// How the source is put on what is there: a number of `blend`.
    pub const BLEND: u32 = 31;
    pub const HOLE: u32 = 1 << 5;
    /// The target's alpha becomes 255.
    pub const OPAQUE: u32 = 1 << 6;
    /// A gradient or a picture begins again where it ends.
    pub const REPEAT: u32 = 1 << 7;
    /// A picture's texels are not mixed.
    pub const NEAREST: u32 = 1 << 8;
    /// A picture's alpha is taken as 255.
    pub const SOLID: u32 = 1 << 9;
    /// A picture's first channel, or its alpha, says how much there is of the color.
    pub const RED: u32 = 1 << 10;
    pub const ALPHA: u32 = 1 << 11;
    /// A shadow is where its box is not.
    pub const INSIDE: u32 = 1 << 12;
    /// A blur goes down and not across.
    pub const DOWN: u32 = 1 << 13;
    pub const ALL: u32 = (1 << 14) - 1;
}

/// The modes of W3C's Compositing and Blending, and three that put things together.
pub mod blend {
    pub const NORMAL: u32 = 0;
    pub const MULTIPLY: u32 = 1;
    pub const SCREEN: u32 = 2;
    pub const OVERLAY: u32 = 3;
    pub const DARKEN: u32 = 4;
    pub const LIGHTEN: u32 = 5;
    pub const COLOR_DODGE: u32 = 6;
    pub const COLOR_BURN: u32 = 7;
    pub const HARD_LIGHT: u32 = 8;
    pub const SOFT_LIGHT: u32 = 9;
    pub const DIFFERENCE: u32 = 10;
    pub const EXCLUSION: u32 = 11;
    pub const HUE: u32 = 12;
    pub const SATURATION: u32 = 13;
    pub const COLOR: u32 = 14;
    pub const LUMINOSITY: u32 = 15;
    /// The sum, at most 255.
    pub const PLUS: u32 = 16;
    /// What is there stays as far as the source has alpha.
    pub const KEEP: u32 = 17;
    /// It goes as far as the source has alpha.
    pub const CUT: u32 = 18;
    pub const COUNT: u32 = 19;
}

/// The largest number that a float of a command may be.
const LARGEST: f32 = 16_777_216.0;
/// The smallest size that is not 0.
const SMALLEST: f32 = 1.0 / 65_536.0;
fn size(word: u32) -> bool {
    small(word).is_some_and(|v| v >= SMALLEST)
}
fn small(word: u32) -> Option<f32> {
    let v = f32::from_bits(word);
    (v >= -LARGEST && v <= LARGEST).then_some(v)
}

/// Whether `words` are a shape (`block::SHAPE` of them).
pub fn shape(words: &[u32]) -> bool {
    words.len() == block::SHAPE && words.iter().all(|&w| small(w).is_some()) && boxed(&words[6..18])
        && words[18..].iter().all(|&w| size(w))
}
/// Whether the numbers are a box and radii.
fn boxed(words: &[u32]) -> bool {
    let v = |i: usize| f32::from_bits(words[i]);
    words.iter().all(|&w| small(w).is_some()) && v(0) <= v(2) && v(1) <= v(3) && (4..12).all(|i| words[i] == 0 || size(words[i]))
}

/// Whether `block` is one for `source`. A word that is not used is 0.
pub fn valid(source: u32, flags: u32, block: &[u32], tex: Option<SourceInfo>) -> bool {
    use self::{block as b, flags as f, source as s};
    if source >= s::COUNT || flags & !f::ALL != 0 || flags & f::BLEND >= blend::COUNT || block.len() < b::WORDS {
        return false;
    }
    let allowed = f::BLEND | f::HOLE | f::OPAQUE | match source {
        s::LINEAR | s::RADIAL | s::CONIC => f::REPEAT,
        s::PICTURE => f::REPEAT | f::NEAREST | f::SOLID | f::RED | f::ALPHA,
        s::SHADOW => f::INSIDE,
        s::BLUR => f::DOWN,
        _ => 0,
    };
    if flags & !allowed != 0 || flags & (f::RED | f::ALPHA) == f::RED | f::ALPHA || !shape(&block[..b::SHAPE]) {
        return false;
    }
    let zero = |from: usize, to: usize| block[from..to].iter().all(|&w| w == 0);
    if !(if flags & f::HOLE != 0 { boxed(&block[b::HOLE..b::MATRIX]) } else { zero(b::HOLE, b::MATRIX) }) {
        return false;
    }
    if block[b::MATRIX..b::OPACITY].iter().any(|&w| small(w).is_none()) || block[b::OPACITY] > 255 {
        return false;
    }
    let (from, taps, count) = (&block[b::FROM..b::TAPS], block[b::TAPS], block[b::COUNT] as usize);
    let tail = &block[b::WORDS..];
    match source {
        s::LINEAR | s::RADIAL | s::CONIC => {
            let place = |i: usize| f32::from_bits(tail[b::STOP * i]);
            zero(b::COLOR, b::COUNT) && (1..=STOPS).contains(&count) && tail.len() == b::STOP * count
                && (0..count).all(|i| small(tail[b::STOP * i]).is_some() && small(tail[b::STOP * i + 1]).is_some_and(|v| v >= 0.0)
                    && (i == 0 || place(i - 1) <= place(i)))
        }
        s::PICTURE | s::BLUR => {
            let Some(tex) = tex else { return false };
            let inside = from[0] < from[2] && from[1] < from[3] && from[2] <= tex.width && from[3] <= tex.height;
            inside && if source == s::PICTURE {
                (1..=TAPS).contains(&taps) && count == 0 && tail.is_empty()
                    && (flags & (f::RED | f::ALPHA) != 0 || (block[b::COLOR] == 0 && tex.format != crate::format::R8))
            } else {
                // Whole pixels between a pixel and its texel.
                let m = [32, 33, 34, 35, 36, 37].map(|i: usize| f32::from_bits(block[i]));
                let whole = |v: f32| v >= -LARGEST / 256.0 && v <= LARGEST / 256.0 && (v as i32) as f32 == v;
                let sum = tail.iter().enumerate().map(|(i, &w)| u64::from(w) * if i == 0 { 1 } else { 2 }).sum::<u64>();
                [m[0], m[1], m[3], m[4]] == [1.0, 0.0, 0.0, 1.0] && whole(m[2]) && whole(m[5]) && tex.format != crate::format::R8
                    && taps == 0 && block[b::COLOR] == 0 && (1..=WEIGHTS).contains(&count) && tail.len() == count && sum == 65_536
            }
        }
        s::SHADOW => {
            zero(b::TAPS, b::WORDS) && tail.is_empty() && from[..2].iter().all(|&w| small(w).is_some_and(|v| v >= 0.0)) && (from[2] == 0 || size(from[2])) && size(from[3])
                && f32::from_bits(from[2]) <= f32::from_bits(from[0]) && f32::from_bits(from[2]) <= f32::from_bits(from[1])
        }
        _ => zero(b::FROM, b::WORDS) && tail.is_empty(),
    }
}

/// The steps of work of one pixel (`draw::steps`).
pub fn steps(source: u32, flags: u32, block: &[u32]) -> u64 {
    use self::{block as b, source as s};
    let count = u64::from(block[b::COUNT]);
    let inside = match source {
        s::LINEAR | s::RADIAL | s::CONIC => 2 + count / 2,
        s::PICTURE => 2 + 2 * u64::from(block[b::TAPS]) * u64::from(block[b::TAPS]),
        s::SHADOW if block[b::FROM + 2] == 0 => 4,
        s::SHADOW => 32,
        s::BLUR => 2 + count,
        _ => 0,
    };
    4 + inside + if flags & self::flags::BLEND != 0 { 4 } else { 0 }
}
/// What each clip that holds adds to a pixel's work.
pub const CLIP_STEPS: u64 = 4;

/// Write a `PAINT`.
pub fn encode(out: &mut impl Extend<u32>, source: u32, flags: u32, texture: u64, block: &[u32], rects: &[[i32; 4]]) {
    out.extend([PAINT, (HEADER + 4 * rects.len() + block.len()) as u32, source, flags, texture as u32, (texture >> 32) as u32]);
    out.extend([rects.len() as u32, block.len() as u32]);
    rects.iter().for_each(|r| out.extend(r.map(|v| v as u32)));
    out.extend(block.iter().copied());
}
/// Write a `CLIP`.
pub fn encode_clips(out: &mut impl Extend<u32>, shapes: &[[u32; block::SHAPE]]) {
    out.extend([CLIP, (3 + block::SHAPE * shapes.len()) as u32, shapes.len() as u32]);
    shapes.iter().for_each(|s| out.extend(*s));
}
