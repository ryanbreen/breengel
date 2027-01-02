//! A device that has no memory for a while: what it refused is drawn in the next frame, and a glyph that is broken is not
//! asked for again. It needs `--features watch`.

use std::sync::atomic::{AtomicU32, Ordering::Relaxed};

use breengel_system::gpu::{self, abi::errno, watch};
use libfont::color::{Act, Colored, Extend, Paint, Stop};
use libfont::path::{next_id, Outlines, Path};
use libfont::FontError;
use libgfx::color::Color;
use libgfx::glyphs::{draw_glyphs, Glyph};
use libgfx::paint::{Matrix, Rgba};
use libgfx::surface::{Format, Surface};

/// `glyph % 8` says what it is, and the rest makes it another one.
struct Font { id: u64, asked: AtomicU32 }
impl Font {
    fn new() -> Self { Self { id: next_id(), asked: AtomicU32::new(0) } }
}
const SAME: [f32; 6] = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0];
fn square(from: f32, to: f32) -> Path { Path::polygon(&[[from, from], [to, from], [to, to], [from, to]]) }
impl Outlines for Font {
    fn id(&self) -> u64 { self.id }
    fn em(&self) -> f32 { 100.0 }
    fn outline(&self, glyph: u32, path: &mut Path) -> Result<(), FontError> {
        self.asked.fetch_add(1, Relaxed);
        if glyph % 8 == 7 { return Err(FontError::BadGlyph); }
        *path = square((glyph / 8) as f32, 80.0);
        Ok(())
    }
    fn has_colors(&self) -> bool { true }
    fn color(&self, glyph: u32, _: f32, _: [u8; 4]) -> Option<Colored<'_>> {
        self.asked.fetch_add(1, Relaxed);
        let stops = || vec![Stop { at: 0.0, color: [250, 10, 20, 255] }, Stop { at: 1.0, color: [0, 120, 240, 255] }];
        let fill = |paint| Act::Fill { path: Some(square((glyph / 8) as f32, 60.0)), paint, matrix: SAME };
        let acts = match glyph % 8 {
            // Two kinds of letters without colors.
            0 | 1 | 7 => return None,
            2 => vec![fill(Paint::Color([10, 200, 40, 255]))],
            3 => vec![fill(Paint::Linear { from: [0.0, 0.0], to: [60.0, 0.0], stops: stops(), extend: Extend::Pad })],
            4 => vec![Act::Begin, fill(Paint::Color([10, 200, 40, 255])), Act::Begin, fill(Paint::Color([90, 20, 40, 120])), Act::End(0), Act::Keep(square(10.0, 50.0)), Act::End(0)],
            5 => vec![fill(Paint::Radial { from: ([10.0, 10.0], 0.0), to: ([30.0, 30.0], 70.0), stops: stops(), extend: Extend::Pad })],
            _ => return Some(Colored::Picture { png: PICTURE, left: 0.0, bottom: 0.0, scale: 30.0 }),
        };
        Some(Colored::Acts(acts, [0.0, 0.0, 60.0, 60.0]))
    }
}
/// Two by two pixels of one color.
const PICTURE: &[u8] = &[
    0x89, 0x50, 0x4e, 0x47, 0xd, 0xa, 0x1a, 0xa, 0, 0, 0, 0xd, 0x49, 0x48, 0x44, 0x52, 0, 0, 0, 2, 0, 0, 0, 2,
    8, 2, 0, 0, 0, 0xfd, 0xd4, 0x9a, 0x73, 0, 0, 0, 0x19, 0x49, 0x44, 0x41, 0x54, 0x78, 1, 1, 0xe, 0, 0xf1, 0xff,
    0, 0xc8, 0x64, 0x32, 0xc8, 0x64, 0x32, 0, 0xc8, 0x64, 0x32, 0xc8, 0x64, 0x32, 0x28, 0xae, 5, 0x79, 0x2a, 0xbd, 0x4a, 0x8e, 0, 0,
    0, 0, 0x49, 0x45, 0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
];

/// One frame. What the surface says is left aside where a stream was refused.
fn frame(font: &Font, size: f32, turn: f64) -> Option<Vec<u8>> {
    let mut s = Surface::new(700, 500, Format::BGRX).ok()?;
    s.batch(|s| {
        s.clear(Color::rgb(240, 240, 230));
        s.push_matrix(&Matrix::rotate(turn));
        let glyphs: Vec<Glyph> = (0..16).map(|i| Glyph { id: i, x: 10.0 + 70.0 * (i % 8) as f32, y: 200.0 + 180.0 * (i / 8) as f32 }).collect();
        draw_glyphs(s, font, size, &glyphs, Rgba::new(20, 30, 60, 255));
    });
    let mut pixels = vec![0; 4 * 700 * 500];
    (s.error().is_none() && s.wait().is_ok() && s.read(&mut pixels, 4 * 700).is_ok()).then_some(pixels)
}

#[test]
fn what_is_refused_for_want_of_memory_is_drawn_in_the_next_frame() {
    // Small, kept as pictures, and too large to be kept.
    for (size, turn) in [(24.0, 0.0), (150.0, 0.02), (900.0, 0.0)] {
        // Its first frame makes what every frame needs.
        let good = Font::new();
        frame(&good, size, turn).unwrap();
        watch::refuse(u64::MAX, 0, 0);
        let fresh = Font::new();
        let want = frame(&fresh, size, turn).unwrap();
        let requests = watch::asked();
        println!("{size}: {requests} requests for a frame");
        assert!(requests > 4);
        let mut bad = Vec::new();
        for first in 0..requests {
            for count in [1, u64::MAX] {
                // The third is that there is no space.
                let error = [errno::ENOMEM, errno::EAGAIN, 28, errno::EDQUOT][(first % 3 + count % 2) as usize];
                libgfx::glyphs::forget();
                let font = Font::new();
                watch::refuse(first, count, -error);
                frame(&font, size, turn);
                watch::refuse(u64::MAX, 0, 0);
                if frame(&font, size, turn).as_ref() != Some(&want) { bad.push((error, first, count, 0)); }
                // From then on nothing is asked for, but where the pictures of other fonts had to go.
                let again = [0; 2].map(|_| {
                    let asked = font.asked.load(Relaxed);
                    frame(&font, size, turn);
                    font.asked.load(Relaxed) - asked
                });
                if size < 200.0 && again[1] != 0 { bad.push((error, first, count, again[1])); }
            }
        }
        assert!(bad.is_empty(), "at {size}, {} of {}: {:?}", bad.len(), requests * 2, &bad[..bad.len().min(12)]);
    }
    println!("{:?}", gpu::counters());
}
