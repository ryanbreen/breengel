//! A picture that is made so small that one pixel of it stands for more than a device reads for one.

use libgfx::{blit::{blit_stretched, Source}, color::Color, surface::{Format, Rect, Surface}, work};

#[test]
fn a_large_picture_shrinks_to_a_few_pixels() {
    let side = 6000;
    let (left, right) = (Color::rgb(250, 120, 7), Color::rgb(3, 90, 200));
    let mut large = Surface::new(side, side, Format::BGRX).unwrap();
    large.batch(|large| {
        large.clear(left);
        large.push_clip(Rect::new(side as i32 / 2, 0, side as i32 / 2, side as i32));
        large.clear(right);
        large.pop_clip();
    });
    let mut small = Surface::new(4, 2, Format::BGRX).unwrap();
    small.clear(Color::BLACK);
    blit_stretched(&mut small, &large, Rect::new(1, 0, 2, 1), Rect::new(0, 0, side as i32, side as i32));
    let mut pixels = [0; 4 * 2 * 4];
    small.wait().and_then(|()| small.read(&mut pixels, 16)).expect("no loss of the device");
    let bgra = |c: Color| [c.b, c.g, c.r, 255];
    assert_eq!(pixels[..16], [bgra(Color::BLACK), bgra(left), bgra(right), bgra(Color::BLACK)].concat());

    // Where the picture is not seen, it is not shrunk either.
    small.push_clip(Rect::new(3, 1, 1, 1));
    work::reset();
    blit_stretched(&mut small, &large, Rect::new(1, 0, 2, 1), Rect::new(0, 0, side as i32, side as i32));
    assert_eq!(work::steps(), 0);
    small.pop_clip();

    // A picture that cannot be read is an error of the surface that it was drawn on, whose pixels stay.
    struct Gone(usize);
    impl Source for Gone {
        fn resource(&self) -> u64 { u64::MAX }
        fn width(&self) -> usize { self.0 }
        fn height(&self) -> usize { self.0 }
        fn format(&self) -> Format { Format::BGRX }
    }
    assert_eq!(small.wait(), Ok(()));
    blit_stretched(&mut small, &Gone(side), Rect::new(0, 0, 4, 1), Rect::new(0, 0, side as i32, side as i32));
    assert!(small.wait().is_err());
    let mut after = pixels;
    small.read(&mut after, 16).expect("the pixels");
    assert_eq!(after, pixels);
}
