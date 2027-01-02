//! A picture never reads a texel outside of its rectangle, whatever the matrix and however large the numbers that it makes.

use libgfx_ref::paint::{paint, Texels};

#[test]
fn a_picture_reads_its_own_texels_alone() {
    let mut seed = 0x9e37_79b9_7f4a_7c15u64;
    let mut next = |n: u64| { seed ^= seed << 13; seed ^= seed >> 7; seed ^= seed << 17; (seed >> 11) % n };
    for round in 0..400_000 {
        let [x0, y0] = [next(50) as u32, next(50) as u32];
        let [x1, y1] = [x0 + 1 + next(40) as u32, y0 + 1 + next(40) as u32];
        let mut words = [0u32; 46];
        // A shape over every pixel.
        for (at, v) in [(0, 1.0f32), (4, 1.0), (6, -1e6), (7, -1e6), (8, 1e6), (9, 1e6), (18, 1.0), (19, 1.0)] { words[at] = v.to_bits(); }
        for at in 32..38 {
            let large = 2f32.powi(next(25) as i32);
            words[at] = ((next(2001) as f32 / 1000.0 - 1.0) * large).clamp(-16_777_216.0, 16_777_216.0).to_bits();
        }
        words[38] = 255;
        words[40..44].copy_from_slice(&[x0, y0, x1, y1]);
        words[44] = 1 + next(3) as u32;
        // With and without `REPEAT` and `NEAREST`.
        let flags = (next(4) as u32) << 7;
        let read = |x: u32, y: u32| {
            assert!((x0..x1).contains(&x) && (y0..y1).contains(&y), "round {round}: {x}, {y} of {x0}, {y0} to {x1}, {y1}, flags {flags:#x}");
            [1, 2, 3, 255]
        };
        paint(4, flags, &words, &Texels(&read), next(16_384) as u32, next(16_384) as u32, [0; 4]);
    }
}
