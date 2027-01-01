//! In a program of its own: every other test would lose its device too.

use breengel_system::gpu;
use libgfx::{color::Color, surface::{Format, Surface}, ttf_font::{self, CachedFont, Font}};

#[test]
fn what_is_drawn_after_a_loss_is_what_was_drawn_before() {
    let bytes = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/../../fonts/DejaVuSans.ttf")).unwrap();
    let mut font = CachedFont::with_default_cache(Font::parse(&bytes).unwrap());
    let mut picture = || {
        let mut surface = Surface::new(120, 40, Format::BGRX).unwrap();
        surface.batch(|surface| {
            surface.clear(Color::rgb(20, 30, 40));
            ttf_font::draw_text(surface, &mut font, "Loss", 4, 4, 20.0, Color::rgb(250, 240, 230));
            libgfx::smooth::rounded_rect(surface, 70, 4, 30, 30, 8, Color::rgb(90, 120, 200));
        });
        let mut pixels = vec![0; 120 * 40 * 4];
        surface.wait().and_then(|()| surface.read(&mut pixels, 120 * 4)).map(|()| pixels)
    };
    let before = picture().unwrap();
    gpu::lose_device();
    // The first frame after the loss may be lost with it. The next is whole.
    let after = (0..3).find_map(|_| picture().ok()).expect("a picture on the new device");
    assert!(before == after);
}
