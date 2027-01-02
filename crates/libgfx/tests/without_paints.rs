//! A device that takes no `PAINT`, as some of Breenix's: `paint` and `glyphs` draw the nearest picture there, and
//! nothing that the device refuses.

use breengel_system::gpu::WITHOUT_PAINTS;
use libgfx::blit::{Layout, Texture};
use libgfx::glyphs::{self, Rule};
use libgfx::matrix::Matrix;
use libgfx::paint::{self, blend, Area, Corners, Fill, Filter, Rgba, Stop, Style};
use libgfx::surface::{Format, Rect, Surface};

const RED: Rgba = Rgba::new(255, 0, 0, 255);
const BLUE: Rgba = Rgba::new(0, 0, 255, 255);

/// The red, green, and blue of pixels of a white surface that was drawn on.
fn drawn(draw: impl FnOnce(&mut Surface)) -> impl Fn(usize, usize) -> [u8; 3] {
    WITHOUT_PAINTS.store(true, std::sync::atomic::Ordering::Relaxed);
    let mut s = Surface::new(64, 48, Format::BGRX).unwrap();
    paint::fill(&mut s, Area::new(0.0, 0.0, 64.0, 48.0), Corners::SQUARE, Rgba::new(255, 255, 255, 255), Style::PLAIN);
    draw(&mut s);
    assert_eq!(s.error(), None);
    let mut bytes = vec![0; 4 * 64 * 48];
    s.read(&mut bytes, 4 * 64).unwrap();
    move |x, y| { let at = 4 * (64 * y + x); [bytes[at + 2], bytes[at + 1], bytes[at]] }
}
const WHITE: [u8; 3] = [255; 3];

#[test]
fn colors_are_there_or_not() {
    let at = drawn(|s| {
        paint::fill(s, Area::new(4.4, 4.0, 10.0, 10.0), Corners::SQUARE, RED, Style::PLAIN);
        paint::fill(s, Area::new(20.0, 4.0, 10.0, 10.0), Corners::SQUARE, Rgba { a: 200, ..BLUE }, Style::PLAIN);
        paint::fill(s, Area::new(36.0, 4.0, 10.0, 10.0), Corners::SQUARE, BLUE, Style::opacity(40));
        paint::fill(s, Area::new(4.0, 20.0, 20.0, 20.0), Corners::round(10.0), RED, Style::PLAIN);
        paint::ring(s, (Area::new(30.0, 20.0, 20.0, 20.0), Corners::round(3.0)), (Area::new(32.0, 22.0, 16.0, 16.0), Corners::SQUARE), Fill::Color(BLUE), Style::PLAIN);
        paint::shadow(s, Area::new(52.0, 20.0, 8.0, 8.0), Corners::SQUARE, 4.0, RED, None);
        paint::fill(s, Area::new(0.0, 40.0, 64.0, 8.0), Corners::SQUARE, RED, Style::blend(blend::CUT));
    });
    assert_eq!([at(3, 4), at(4, 4), at(13, 13), at(14, 4)], [WHITE, [255, 0, 0], [255, 0, 0], WHITE]);
    assert_eq!([at(25, 9), at(40, 9), at(56, 24), at(60, 44)], [[0, 0, 255], WHITE, WHITE, WHITE]);
    assert_eq!([at(4, 20), at(14, 30), at(14, 20)], [WHITE, [255, 0, 0], [255, 0, 0]]);
    assert_eq!([at(31, 30), at(40, 30), at(40, 39)], [[0, 0, 255], WHITE, [0, 0, 255]]);
}

#[test]
fn gradients_pictures_and_turned_boxes_are_near() {
    let stops = [Stop { at: 0.0, color: RED }, Stop { at: 1.0, color: BLUE }];
    let solid = Texture::from_pixels(2, 1, &[9, 9, 9, 255, 90, 90, 90, 255], 8, Layout::Bgrx).unwrap();
    let clear = Texture::from_pixels(2, 1, &[9, 9, 9, 255, 0, 0, 0, 0], 8, Layout::Bgra).unwrap();
    let at = drawn(|s| {
        let all = Area::new(0.0, 0.0, 64.0, 8.0);
        paint::fill_with(s, all, Corners::SQUARE, Fill::Linear { from: [0.0, 0.0], to: [64.0, 0.0], stops: &stops, repeat: false }, Style::PLAIN);
        paint::fill_with(s, Area::new(0.0, 10.0, 8.0, 8.0), Corners::SQUARE, Fill::Conic { center: [4.0, 14.0], start: 0.0, stops: &stops, repeat: false }, Style::PLAIN);
        paint::picture(s, &solid, Area::new(10.0, 10.0, 8.0, 4.0), Style::PLAIN);
        paint::picture(s, &clear, Area::new(20.0, 10.0, 8.0, 4.0), Style::PLAIN);
        let (source, from, to): (&dyn libgfx::blit::Source, _, _) = (&clear, Area::new(0.0, 0.0, 2.0, 1.0), Area::new(30.0, 10.0, 2.0, 1.0));
        paint::fill_with(s, Area::new(30.0, 10.0, 8.0, 2.0), Corners::SQUARE, Fill::Picture { source, from, to, smooth: true, repeat: true }, Style::PLAIN);
        s.push_matrix(&Matrix::translate(20.0, 35.0));
        s.push_matrix(&Matrix::rotate(0.125));
        paint::fill(s, Area::new(-8.0, -8.0, 16.0, 16.0), Corners::SQUARE, RED, Style::PLAIN);
    });
    let near = |got: [u8; 3], want: [i32; 3]| assert!((0..3).all(|i| (i32::from(got[i]) - want[i]).abs() < 4), "{got:?}, not {want:?}");
    near(at(0, 3), [253, 0, 2]);
    near(at(32, 3), [126, 0, 129]);
    near(at(63, 3), [2, 0, 253]);
    assert_eq!(at(4, 12), [0, 0, 255]);
    assert_eq!([at(10, 10), at(13, 13), at(14, 10), at(18, 10)], [[9; 3], [9; 3], [90; 3], WHITE]);
    assert_eq!([at(20, 10), at(24, 10), at(30, 10), at(31, 10), at(36, 11)], [[9; 3], WHITE, [9; 3], WHITE, [9; 3]]);
    assert_eq!([at(20, 35), at(20, 26), at(13, 28)], [[255, 0, 0], [255, 0, 0], WHITE]);
}

#[test]
fn groups_clips_blurs_and_paths_draw_what_is_in_them() {
    let stops = [Stop { at: 0.0, color: RED }, Stop { at: 1.0, color: BLUE }];
    let at = drawn(|s| {
        let box_of = |x: i32| (Rect::new(x, 4, 12, 12), Area::new(x as f32, 4.0, 12.0, 12.0));
        for (x, style) in [(2, Style::opacity(200)), (18, Style::opacity(20)), (34, Style::blend(blend::MULTIPLY)), (50, Style::blend(blend::KEEP))] {
            let (bounds, area) = box_of(x);
            s.group(bounds, style, &[Filter::Blur(2.0)], |s| paint::fill(s, area, Corners::SQUARE, RED, Style::PLAIN));
        }
        s.push_round_clip(Area::new(4.0, 20.0, 10.0, 10.0), Corners::round(4.0));
        paint::fill(s, Area::new(0.0, 0.0, 64.0, 48.0), Corners::SQUARE, BLUE, Style::PLAIN);
        s.pop_clip();
        s.blur_behind(Area::new(0.0, 0.0, 64.0, 48.0), Corners::SQUARE, 3.0);
        for (x, fill, style) in [(20.0, Fill::Color(Rgba { a: 180, ..RED }), Style::PLAIN), (34.0, Fill::Linear { from: [0.0; 2], to: [9.0, 9.0], stops: &stops, repeat: false }, Style::PLAIN), (48.0, Fill::Color(RED), Style::opacity(90))] {
            let mut path = libfont::path::Path::new();
            path.move_to(x, 20.0);
            path.line_to(x + 10.0, 20.0);
            path.line_to(x + 10.0, 30.0);
            path.line_to(x, 30.0);
            path.close();
            glyphs::fill_path(s, &path, Rule::NonZero, fill, style).unwrap();
        }
    });
    assert_eq!([at(8, 10), at(24, 10), at(40, 10), at(56, 10)], [[255, 0, 0], WHITE, [255, 0, 0], WHITE]);
    assert_eq!([at(4, 20), at(13, 29), at(14, 29)], [[0, 0, 255], [0, 0, 255], WHITE]);
    assert_eq!([at(25, 25), at(39, 25), at(53, 25)], [[255, 0, 0], [0, 0, 255], WHITE]);
}
