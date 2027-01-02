//! What a page may ask of `paint` and `glyphs`, and what a font may: each call comes to its end at a price that is known, and
//! one glyph that cannot be drawn leaves the rest of the frame as it is.

use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
use std::time::{Duration, Instant};

use breengel_system::gpu;
use libfont::color::{Act, Colored, Extend, Paint, Stop as Part};
use libfont::path::{next_id, Outlines, Path};
use libgfx::blit::Texture;
use libgfx::color::Color;
use libgfx::glyphs::{draw_glyphs, fill_path, Glyph, Rule};
use libgfx::paint::{self, blend, Area, Corners, Fill, Filter, Matrix, Rgba, Stop, Style};
use libgfx::surface::{Format, Rect, Surface};

const INK: Rgba = Rgba::new(200, 30, 60, 255);
const SAME: [f32; 6] = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0];

/// One test at a time: they look at what the device holds, and at what is kept.
static ALONE: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn drawn(w: usize, h: usize, draw: impl FnOnce(&mut Surface)) -> Vec<[u8; 4]> {
    let mut s = Surface::new(w, h, Format::BGRX).unwrap();
    s.batch(|s| { s.clear(Color::rgb(240, 240, 230)); draw(s); });
    assert_eq!(s.error(), None);
    let mut bytes = vec![0; 4 * w * h];
    s.wait().and_then(|()| s.read(&mut bytes, 4 * w)).unwrap();
    bytes.chunks(4).map(|p| [p[2], p[1], p[0], p[3]]).collect()
}
fn texture(w: usize, h: usize, at: impl Fn(usize, usize) -> [u8; 4]) -> Texture {
    let bytes: Vec<u8> = (0..h).flat_map(|y| (0..w).map(move |x| (x, y))).flat_map(|(x, y)| { let [r, g, b, a] = at(x, y); [b, g, r, a] }).collect();
    Texture::from_pixels(w, h, &bytes, 4 * w, libgfx::blit::Layout::Bgra).unwrap()
}

#[test]
fn a_picture_of_any_size_is_drawn_in_few_steps() {
    let _alone = ALONE.lock();
    let blue = texture(64, 64, |_, _| [0, 0, 255, 255]);
    for (w, h) in [(0.05, 20.0), (20.0, 0.05), (0.0001, 0.0001), (1e-30, 20.0), (0.9, 0.9)] {
        drawn(32, 32, |s| paint::picture(s, &blue, Area::new(5.0, 5.0, w, h), Style::PLAIN));
    }
    // An animation that grows from nearly nothing.
    for by in [0.0001, 0.0005, 0.003] {
        drawn(32, 32, |s| { s.push_matrix(&Matrix::scale(by, by)); paint::picture(s, &blue, Area::new(0.0, 0.0, 300.0, 300.0), Style::PLAIN); });
    }
    // As the tiles of a pattern, each much smaller than a pixel: the color of the picture is everywhere.
    let to = Area::new(0.0, 0.0, 0.01, 0.01);
    let all = drawn(8, 8, |s| paint::fill_with(s, Area::new(0.0, 0.0, 8.0, 8.0), Corners::SQUARE, Fill::Picture { source: &blue, from: Area::new(0.0, 0.0, 64.0, 64.0), to, smooth: true, repeat: true }, Style::PLAIN));
    assert!(all.iter().all(|p| *p == [0, 0, 255, 255]), "{:?}", all[0]);
}

#[test]
fn a_picture_that_repeats_has_nothing_of_what_is_beside_it() {
    let _alone = ALONE.lock();
    // The part that is drawn is blue, and the rest of the texture is red.
    let inner = texture(16, 16, |x, y| if (4..9).contains(&x) && (3..10).contains(&y) { [0, 0, 255, 255] } else { [255, 0, 0, 255] });
    let from = Area::new(4.0, 3.0, 5.0, 7.0);
    for smooth in [true, false] {
        for (i, (w, h)) in [(5.0, 7.0), (2.5, 3.5), (10.0, 14.0), (3.3, 4.7), (50.0, 7.0), (1e-5, 7.0), (3e-6, 2e-6)].into_iter().enumerate() {
            for turn in [0.0, 0.03, 0.25] {
                let all = drawn(64, 48, |s| {
                    s.push_matrix(&Matrix::rotate(turn));
                    let to = Area::new(-3.0 - 0.37 * i as f32, 0.21, w, h);
                    paint::fill_with(s, Area::new(-100.0, -100.0, 300.0, 300.0), Corners::SQUARE, Fill::Picture { source: &inner, from, to, smooth, repeat: true }, Style::PLAIN);
                });
                assert!(all.iter().all(|p| *p == [0, 0, 255, 255]), "{w} x {h}, {turn} of a turn, smooth {smooth}: {:?}", all.iter().find(|p| p[0] > 0));
            }
        }
    }
}

#[test]
fn a_part_that_a_picture_does_not_have_costs_nothing() {
    let _alone = ALONE.lock();
    let halves = texture(8, 8, |x, _| if x < 4 { [255, 0, 0, 255] } else { [0, 0, 255, 255] });
    let (before, mut most) = (gpu::counters().resource_bytes, 0);
    for (from, smooth) in [(Area::new(-2e6, -2e6, 4e6, 4e6), true), (Area::new(-2e6, 2.0, 4e6, 1.0), true), (Area::new(-2e6, -2e6, 4e6, 4e6), false)] {
        let all = drawn(64, 64, |s| {
            paint::fill_with(s, Area::new(0.0, 0.0, 64.0, 64.0), Corners::SQUARE, Fill::Picture { source: &halves, from, to: Area::new(0.0, 0.0, 64.0, 64.0), smooth, repeat: false }, Style::PLAIN);
            most = most.max(gpu::counters().resource_bytes);
        });
        // The picture lies in the middle, in much less than a pixel, and its edges go on to both sides.
        assert!(all.iter().enumerate().all(|(i, p)| i % 64 >= 31 && i % 64 <= 32 || *p == if i % 64 < 32 { [255, 0, 0, 255] } else { [0, 0, 255, 255] }), "{from:?} {smooth} {:?}", &all[28..36]);
    }
    assert!(most - before < 4 << 20, "{} KiB", (most - before) >> 10);
}

#[test]
fn groups_end_at_a_depth_and_at_some_memory() {
    let _alone = ALONE.lock();
    fn nest(s: &mut Surface, left: u32, most: &mut u64) {
        *most = (*most).max(gpu::counters().resource_bytes);
        paint::fill(s, Area::new(10.0, 10.0, 30.0, 30.0), Corners::round(4.0), Rgba::new(0, 90, 200, 10), Style::PLAIN);
        if left > 0 {
            let all = Rect { x: 0, y: 0, w: s.width() as i32, h: s.height() as i32 };
            let style = Style { opacity: 250, blend: if left % 7 == 0 { blend::MULTIPLY } else { blend::NORMAL } };
            s.group(all, style, &[], |s| nest(s, left - 1, most));
        }
    }
    for side in [256, 2048] {
        let before = gpu::counters().resource_bytes;
        let mut most = 0;
        drawn(side, side, |s| nest(s, 1000, &mut most));
        let held = (most - before) >> 20;
        println!("{side} x {side}, 1,000 deep: {held} MiB");
        assert!(held <= 400, "{held} MiB for groups of {side} x {side}");
    }
    // A filter of each of many groups has its layers too.
    fn filtered(s: &mut Surface, left: u32, most: &mut u64) {
        *most = (*most).max(gpu::counters().resource_bytes);
        paint::fill(s, Area::new(900.0, 900.0, 300.0, 300.0), Corners::SQUARE, INK, Style::PLAIN);
        if left > 0 { s.group(Rect { x: 0, y: 0, w: 2048, h: 2048 }, Style::PLAIN, &[Filter::Shadow { x: 2.0, y: 2.0, sigma: 2.0, color: INK }, Filter::Blur(1.0)], |s| filtered(s, left - 1, most)); }
    }
    let (before, mut most) = (gpu::counters().resource_bytes, 0);
    drawn(2048, 2048, |s| filtered(s, 40, &mut most));
    assert!((most - before) >> 20 <= 800, "{} MiB", (most - before) >> 20);
}

#[test]
fn a_small_group_costs_its_own_size_anywhere() {
    let _alone = ALONE.lock();
    const W: usize = 5120;
    const H: usize = 2880;
    fn nest(s: &mut Surface, at: [i32; 2], left: u32, most: &mut u64) {
        *most = (*most).max(gpu::counters().resource_bytes);
        let [x, y] = at;
        if left > 0 { return s.group(Rect { x, y, w: 4, h: 4 }, Style::opacity(230), &[], |s| nest(s, at, left - 1, most)); }
        paint::fill(s, Area::new(x as f32 - 9.0, y as f32 + 1.0, 50.0, 2.0), Corners::SQUARE, INK, Style::PLAIN);
    }
    let mut s = Surface::new(W, H, Format::BGRX).unwrap();
    for [x, y] in [[5000, 2800], [0, 0], [2561, 1407], [5116, 2876], [70, 2875]] {
        let (before, mut most) = (gpu::counters().resource_bytes, 0);
        s.batch(|s| { s.clear(Color::rgb(240, 240, 230)); nest(s, [x, y], 8, &mut most); });
        assert!(most - before < 1 << 20, "{} KiB at {x}, {y}", (most - before) >> 10);
        let mut bytes = vec![0; 4 * W * H];
        s.wait().and_then(|()| s.read(&mut bytes, 4 * W)).unwrap();
        let part = (230.0f32 / 255.0).powi(8);
        for (i, p) in bytes.chunks(4).enumerate() {
            let (px, py) = ((i % W) as i32, (i / W) as i32);
            let paper = [230.0, 240.0, 240.0];
            let inside = (x..x + 4).contains(&px) && (y + 1..y + 3).contains(&py);
            for c in 0..3 {
                let want = if inside { paper[c] + (f32::from([INK.b, INK.g, INK.r][c]) - paper[c]) * part } else { paper[c] };
                assert!((f32::from(p[c]) - want).abs() <= if inside { 5.0 } else { 0.0 }, "{p:?} and not {want} at {px}, {py}");
            }
        }
    }
}

/// Something of each kind that there is to draw, in the 200 x 160 pixels from (x, y) on.
fn some_of_all(s: &mut Surface, x: i32, y: i32, picture: &Texture) {
    use libgfx::{bitmap_font, blit, font, shapes, smooth};
    let color = Color::rgb(20, 120, 60);
    shapes::fill_rect(s, x + 3, y + 2, 20, 11, color);
    shapes::draw_line(s, x + 30, y + 2, x + 61, y + 19, color);
    shapes::draw_line(s, x + 61, y + 2, x + 40, y + 19, color);
    shapes::fill_circle(s, x + 80, y + 12, 9, color);
    shapes::draw_circle(s, x + 100, y + 12, 9, color);
    shapes::rounded_rect(s, x + 120, y + 2, 30, 18, 6, color);
    shapes::gradient_v(s, x + 155, y + 2, 20, 18, color, Color::rgb(250, 200, 0));
    shapes::shade(s, x + 180, y + 2, 15, 18, color, 128);
    smooth::disc(s, x + 3, y + 22, 15, color);
    smooth::rounded_rect(s, x + 20, y + 22, 25, 15, 5, color);
    smooth::cross(s, x + 50, y + 22, 15, 2, color);
    font::draw_text(s, b"Ag", (x + 70) as usize, (y + 22) as usize, color, 2);
    bitmap_font::draw_text(s, b"Ag", (x + 100) as usize, (y + 22) as usize, color);
    blit::blit(s, picture, x + 125, y + 22);
    blit::blit_over(s, picture, x + 145, y + 22);
    blit::blit_scaled(s, picture, x + 3, y + 45, 2);
    blit::blit_stretched(s, picture, Rect::new(x + 40, y + 45, 23, 31), Rect::new(1, 2, 12, 11));
    let (fx, fy) = (x as f32, y as f32);
    paint::picture(s, picture, Area::new(fx + 70.3, fy + 45.6, 29.0, 27.5), Style::opacity(200));
    paint::picture(s, picture, Area::new(fx + 105.0, fy + 45.0, 3.0, 3.0), Style::PLAIN);
    let stops = [Stop { at: 0.0, color: Rgba::new(250, 0, 40, 255) }, Stop { at: 0.4, color: Rgba::new(0, 90, 250, 90) }];
    for (i, fill) in [Fill::Linear { from: [fx + 110.0, fy + 45.0], to: [fx + 125.0, fy + 60.0], stops: &stops, repeat: true },
        Fill::Radial { center: [fx + 150.0, fy + 60.0], radii: [20.0, 9.0], stops: &stops, repeat: true },
        Fill::Conic { center: [fx + 175.0, fy + 55.0], start: 0.2, stops: &stops, repeat: false }].into_iter().enumerate() {
        paint::fill_with(s, Area::new(fx + 112.5 + 25.0 * i as f32, fy + 45.25, 22.0, 28.0), Corners::round(7.0), fill, Style::blend(blend::MULTIPLY));
    }
    paint::shadow(s, Area::new(fx + 15.0, fy + 95.0, 20.0, 14.0), Corners::round(4.0), 3.0, INK, None);
    let card = Area::new(fx + 50.0, fy + 85.0, 30.0, 30.0);
    paint::inner_shadow(s, card, Corners::round(5.0), (Area::new(fx + 53.0, fy + 88.0, 24.0, 24.0), Corners::round(3.0)), 2.0, INK);
    s.push_matrix(&Matrix::translate(f64::from(x) + 100.0, f64::from(y) + 85.0).with(&Matrix::rotate(0.05)));
    s.push_round_clip(Area::new(0.0, 0.0, 30.0, 25.0), Corners::round(8.0));
    shapes::fill_rect(s, x + 90, y + 85, 40, 20, color);
    paint::fill(s, Area::new(5.0, 5.0, 40.0, 30.0), Corners::SQUARE, INK, Style::opacity(99));
    s.pop_clip();
    s.pop_matrix();
    let star = [[15.0, 0.0], [24.0, 29.0], [0.0, 11.0], [30.0, 11.0], [6.0, 29.0]].map(|[a, b]: [f32; 2]| [a + fx + 140.0, b + fy + 85.0]);
    fill_path(s, &Path::polygon(&star), Rule::EvenOdd, fill_of(&stops, fx), Style::opacity(180)).unwrap();
    fill_path(s, &Path::polygon(&star.map(|[a, b]| [a + 28.0, b])), Rule::NonZero, INK.into(), Style::PLAIN).unwrap();
    s.group(Rect::new(x + 10, y + 125, 40, 30), Style::opacity(150), &[Filter::Shadow { x: 2.0, y: 3.0, sigma: 2.0, color: INK }], |s| shapes::fill_circle(s, x + 30, y + 138, 9, color));
    s.group(Rect::new(x + 60, y + 125, 60, 30), Style::PLAIN, &[Filter::Blur(5.0)], |s| shapes::fill_rect(s, x + 75, y + 135, 25, 9, color));
    s.blur_behind(Area::new(fx + 130.0, fy + 100.0, 50.0, 40.0), Corners::round(9.0), 2.5);
}
fn fill_of<'a>(stops: &'a [Stop], x: f32) -> Fill<'a> {
    Fill::Linear { from: [x + 140.0, 0.0], to: [x + 170.0, 0.0], stops, repeat: false }
}

#[test]
fn what_is_in_a_group_does_not_depend_on_where_its_layer_begins() {
    let _alone = ALONE.lock();
    const W: usize = 900;
    const H: usize = 700;
    let pixels: Vec<u8> = (0..16 * 16u32).flat_map(|i| [(i * 7) as u8, (i % 16 * 9) as u8, (i / 16 * 14) as u8, 255]).collect();
    let picture = Texture::from_pixels(16, 16, &pixels, 64, libgfx::blit::Layout::Bgra).unwrap();
    let (x, y) = (611, 503);
    let of = |bounds: Rect, style: Style| drawn(W, H, |s| {
        paint::fill(s, Area::new(0.0, 0.0, 900.0, 700.0), Corners::SQUARE, Rgba::new(210, 220, 255, 255), Style::PLAIN);
        s.group(bounds, style, &[], |s| some_of_all(s, x, y, &picture));
    });
    for style in [Style::opacity(254), Style { opacity: 130, blend: blend::DARKEN }] {
        // One layer begins at the corner of the surface, and the others where the group does.
        let want = of(Rect::new(0, 0, W as i32, H as i32), style);
        assert!(want.iter().filter(|p| **p != [210, 220, 255, 255]).count() > 8_000);
        for bounds in [Rect::new(x, y, 200, 160), Rect::new(x - 37, y - 5, 260, 190), Rect::new(3, 400, 890, 290)] {
            let got = of(bounds, style);
            let far = want.iter().zip(&got).enumerate().filter(|(_, (a, b))| a.iter().zip(*b).any(|(a, b)| a.abs_diff(*b) > 1)).map(|(i, (a, b))| (i % W, i / W, *a, *b)).collect::<Vec<_>>();
            assert!(far.is_empty(), "{} pixels differ, as {:?} from {x}, {y} on, with {bounds:?}", far.len(), &far[..far.len().min(8)]);
        }
    }
}

#[test]
fn without_room_a_group_is_as_near_to_right_as_it_can_be() {
    let _alone = ALONE.lock();
    let (ink, paper) = ([200, 30, 60, 255], [240, 240, 230, 255]);
    let all = Rect { x: 0, y: 0, w: 64, h: 64 };
    fn deep(s: &mut Surface, left: u32, draw: &dyn Fn(&mut Surface)) {
        if left == 0 { return draw(s); }
        s.group(Rect { x: 0, y: 0, w: 64, h: 64 }, Style::blend(blend::DARKEN), &[], |s| deep(s, left - 1, draw));
    }
    fn faded(s: &mut Surface, by: &[u8]) {
        let Some(&first) = by.first() else { return paint::fill(s, Area::new(8.0, 8.0, 16.0, 16.0), Corners::SQUARE, INK, Style::PLAIN) };
        s.group(Rect { x: 0, y: 0, w: 64, h: 64 }, Style::opacity(first), &[], |s| faded(s, &by[1..]));
    }
    for (by, seen) in [(&[128][..], true), (&[127], false), (&[200, 200], true), (&[200, 200, 200], false), (&[250; 30], true), (&[250; 40], false), (&[10, 255], false)] {
        let got = drawn(64, 64, |s| deep(s, 64, &|s| {
            faded(s, by);
            // What comes after is as it was.
            paint::fill(s, Area::new(40.0, 40.0, 9.0, 9.0), Corners::SQUARE, INK, Style::PLAIN);
        }));
        assert_eq!((got[16 * 64 + 16], got[44 * 64 + 44], got[2]), (if seen { ink } else { paper }, ink, paper), "{by:?}");
    }
    // A filter is left out, and what it would have changed is there.
    let got = drawn(64, 64, |s| deep(s, 64, &|s| s.group(all, Style::PLAIN, &[Filter::Blur(3.0)], |s| faded(s, &[]))));
    assert_eq!((got[8 * 64 + 8], got[7 * 64 + 8]), (ink, paper));
}

#[test]
fn a_mask_that_has_no_room_does_not_paint() {
    let _alone = ALONE.lock();
    let (seen, paper) = ([0, 90, 200, 255], [240, 240, 230, 255]);
    fn nest(s: &mut Surface, left: u32) {
        let all = Rect { x: 0, y: 0, w: 64, h: 64 };
        if left > 0 { return s.group(all, Style::blend(blend::DARKEN), &[], |s| nest(s, left - 1)); }
        paint::fill(s, Area::new(8.0, 8.0, 16.0, 16.0), Corners::SQUARE, Rgba::new(0, 90, 200, 255), Style::PLAIN);
        s.group(all, Style::blend(blend::KEEP), &[], |s| paint::fill(s, Area::new(0.0, 0.0, 64.0, 64.0), Corners::SQUARE, Rgba::new(0, 0, 0, 255), Style::PLAIN));
        s.group(all, Style::blend(blend::CUT), &[], |s| paint::fill(s, Area::new(40.0, 40.0, 9.0, 9.0), Corners::SQUARE, Rgba::new(0, 0, 0, 255), Style::PLAIN));
    }
    for depth in [1, 30, 63, 64, 65, 500] {
        let all = drawn(64, 64, |s| nest(s, depth));
        assert_eq!((all[16 * 64 + 16], all[44 * 64 + 44], all[2]), (seen, paper, paper), "{depth} deep");
    }
}

#[test]
fn a_layer_shows_nothing_of_the_group_before() {
    let _alone = ALONE.lock();
    // The pool is filled with one color or another, and then a box of glass lies over the edge of a small group.
    let glass = |before: Rgba| drawn(128, 128, |s| {
        let all = Rect { x: 0, y: 0, w: 128, h: 128 };
        for _ in 0..3 {
            s.group(all, Style::opacity(200), &[], |s| s.group(all, Style::opacity(200), &[], |s| paint::fill(s, all.into(), Corners::SQUARE, before, Style::PLAIN)));
        }
        paint::fill(s, all.into(), Corners::SQUARE, Color::rgb(9, 9, 9), Style::PLAIN);
        s.group(Rect { x: 40, y: 40, w: 40, h: 40 }, Style::opacity(254), &[], |s| {
            paint::fill(s, Area::new(40.0, 40.0, 40.0, 40.0), Corners::SQUARE, Rgba::new(0, 255, 0, 255), Style::PLAIN);
            s.blur_behind(Area::new(30.0, 30.0, 60.0, 60.0), Corners::SQUARE, 6.0);
        });
    });
    let (red, blue) = (glass(Rgba::new(255, 0, 0, 255)), glass(Rgba::new(0, 0, 255, 255)));
    assert!(red == blue);
    assert!(red[60 * 128 + 41][1] > 250, "{:?}", red[60 * 128 + 41]);
}

/// A font whose glyphs are what is asked for.
struct Made { id: u64, color: fn(u32) -> Option<Colored<'static>>, outline: fn(u32, &mut Path) -> Result<(), libfont::FontError>, asked: AtomicU32 }
impl Made {
    fn new(color: fn(u32) -> Option<Colored<'static>>, outline: fn(u32, &mut Path) -> Result<(), libfont::FontError>) -> Self { Self { id: next_id(), color, outline, asked: AtomicU32::new(0) } }
}
impl Outlines for Made {
    fn id(&self) -> u64 { self.id }
    fn em(&self) -> f32 { 100.0 }
    fn outline(&self, glyph: u32, path: &mut Path) -> Result<(), libfont::FontError> { self.asked.fetch_add(1, Relaxed); (self.outline)(glyph, path) }
    fn has_colors(&self) -> bool { true }
    fn color(&self, glyph: u32, _: f32, _: [u8; 4]) -> Option<Colored<'_>> { self.asked.fetch_add(1, Relaxed); (self.color)(glyph) }
}
fn square(from: f32, to: f32) -> Path { Path::polygon(&[[from, from], [to, from], [to, to], [from, to]]) }
/// Lines up and down, more than a path may have.
fn comb(teeth: u32) -> Path { Path::polygon(&(0..teeth).map(|i| [i as f32 * 100.0 / teeth as f32, if i % 2 == 0 { 0.0 } else { 100.0 }]).collect::<Vec<_>>()) }
fn stops() -> Vec<Part> { vec![Part { at: 0.0, color: [250, 10, 20, 255] }, Part { at: 1.0, color: [0, 120, 240, 255] }] }

#[test]
fn a_glyph_that_fails_is_left_out_and_not_asked_for_again() {
    let _alone = ALONE.lock();
    fn color(glyph: u32) -> Option<Colored<'static>> {
        let fill = |path: Path| Act::Fill { path: Some(path), paint: Paint::Color([0, 0, 0, 255]), matrix: SAME };
        let circles = || Paint::Radial { from: ([0.0, 0.0], 5.0), to: ([20.0, 15.0], 300.0), stops: stops(), extend: Extend::Pad };
        let all = [0.0, 0.0, 100.0, 100.0];
        match glyph {
            1 | 2 => None,
            // Too many lines in one path. It is known only when the path is made.
            3 => Some(Colored::Acts(vec![fill(comb(200_000))], all)),
            4 => Some(Colored::Acts((0..2000).map(|_| Act::Fill { path: None, paint: circles(), matrix: SAME }).collect(), all)),
            5 => Some(Colored::Acts((0..3000).map(|i| if i < 1500 { Act::Begin } else { Act::End(0) }).collect(), all)),
            6 => Some(Colored::Picture { png: b"\x89PNG", left: 0.0, bottom: 0.0, scale: 1.0 }),
            7 => Some(Colored::Acts(vec![fill(square(0.0, 50.0))], [0.0, 0.0, f32::NAN, 1e30])),
            _ => Some(Colored::Acts(vec![fill(square(0.0, 50.0))], all)),
        }
    }
    fn outline(glyph: u32, path: &mut Path) -> Result<(), libfont::FontError> {
        match glyph { 1 => return Err(libfont::FontError::BadGlyph), 2 => *path = comb(200_000), _ => {} }
        Ok(())
    }
    // Small, kept as a picture of its own, and larger than what is kept.
    for size in [20.0, 300.0, 900.0, 5000.0] {
        let font = Made::new(color, outline);
        let good = Glyph { id: 8, x: 100.0, y: 900.0 };
        let want = drawn(1000, 1000, |s| draw_glyphs(s, &font, size, &[good], INK));
        assert!(want.iter().filter(|p| p[0] == 0).count() > 90);
        for glyph in 1..=7 {
            let all = [Glyph { id: glyph, ..good }, good, Glyph { id: glyph, x: 50.0, ..good }];
            let from = Instant::now();
            let got = drawn(1000, 1000, |s| draw_glyphs(s, &font, size, &all, INK));
            let took = from.elapsed();
            assert!(got == want, "glyph {glyph} at {size}");
            assert!(took < Duration::from_secs(40), "glyph {glyph} at {size}: {took:?}");
            let asked = font.asked.load(Relaxed);
            for _ in 0..3 { drawn(1000, 1000, |s| draw_glyphs(s, &font, size, &[all[0]], INK)); }
            assert_eq!(font.asked.load(Relaxed), asked, "glyph {glyph} at {size}");
        }
    }
}

/// Numbers that are the same each time.
struct Random(u64);
impl Random {
    fn next(&mut self, below: u32) -> u32 {
        self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        ((self.0 >> 33) % u64::from(below)) as u32
    }
    fn part(&mut self) -> f64 { f64::from(self.next(1 << 20)) / f64::from(1 << 20) }
    /// Of any size between the two powers of ten, with either sign.
    fn wide(&mut self, low: f64, high: f64) -> f64 {
        let v = 10f64.powf(low + self.part() * (high - low));
        if self.next(2) == 0 { v } else { -v }
    }
}

#[test]
fn a_glyph_under_any_matrix_has_a_price() {
    let _alone = ALONE.lock();
    // The glyph's number says what it is: where its box ends, and how it is painted.
    fn color(glyph: u32) -> Option<Colored<'static>> {
        let mut random = Random(u64::from(glyph));
        let mut side = || random.wide(-3.0, 5.9) as f32;
        let (x, y, w, h) = (side(), side(), side().abs(), side().abs());
        let path = || Path::polygon(&[[x, y], [x + w, y], [x + w, y + h], [x, y + h]]);
        let paint = |kind: u32| match kind {
            0 => Paint::Color([20, 30, 40, 255]),
            1 => Paint::Linear { from: [x, y], to: [x + w, y], stops: stops(), extend: Extend::Repeat },
            2 => Paint::Radial { from: ([x, y], 0.0), to: ([x, y], w), stops: stops(), extend: Extend::Pad },
            3 => Paint::Radial { from: ([x, y], 0.0), to: ([x + w / 2.0, y], h), stops: stops(), extend: Extend::Pad },
            _ => Paint::Sweep { center: [x, y], stops: stops(), extend: Extend::Reflect },
        };
        let mut all: Vec<Act> = (0..1 + random.next(3)).map(|_| {
            let (kind, with) = (random.next(5), random.next(2) == 0);
            Act::Fill { path: with.then(path), paint: paint(kind), matrix: if random.next(3) == 0 { [random.wide(-3.0, 3.0) as f32, 0.5, 1.0, 0.25, random.wide(-3.0, 3.0) as f32, 2.0] } else { SAME } }
        }).collect();
        if random.next(3) == 0 {
            all.insert(0, Act::Begin);
            all.push(Act::Keep(path()));
            all.push(Act::End(0));
        }
        Some(Colored::Acts(all, [x, y, x + w, y + h]))
    }
    let count: u32 = std::env::var("ROUNDS").ok().and_then(|n| n.parse().ok()).unwrap_or(1500);
    let mut random = Random(5);
    let (from, mut slowest) = (Instant::now(), (Duration::ZERO, 0));
    for round in 0..count {
        let font = Made::new(color, |glyph, path| { *path = comb(3 + glyph % 9); Ok(()) });
        let (most, clip) = ([0.0, 3.0, 12.0, 30.0][random.next(4) as usize], random.next(3));
        let number = |random: &mut Random| random.wide(-most, most);
        let (a, d) = (number(&mut random), number(&mut random));
        let (b, c) = if random.next(2) == 0 { (0.0, 0.0) } else { (number(&mut random), number(&mut random)) };
        let size = random.wide(-1.0, 4.8).abs() as f32;
        // Most origins lie on the surface.
        let origin = |random: &mut Random| if random.next(4) == 0 { random.wide(-most, most) } else { random.part() * 200.0 };
        let matrix = Matrix([a, b, c, d, origin(&mut random), origin(&mut random)]);
        let any = |random: &mut Random| random.next(u32::MAX) as i32;
        let clip = match clip {
            0 => Rect { x: 0, y: 0, w: 200, h: 160 },
            1 => Rect { x: random.next(200) as i32, y: random.next(160) as i32, w: random.next(200) as i32, h: random.next(160) as i32 },
            _ => Rect { x: any(&mut random), y: any(&mut random), w: any(&mut random), h: any(&mut random) },
        };
        let glyphs = [Glyph { id: random.next(1 << 23), x: 0.0, y: 0.0 }, Glyph { id: random.next(1 << 23), x: random.wide(-3.0, 30.0) as f32, y: 0.0 }];
        let one = Instant::now();
        let said = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| drawn(200, 160, |s| {
            s.push_clip(clip);
            s.push_matrix(&matrix);
            draw_glyphs(s, &font, size, &glyphs, Rgba::new(200, 30, 60, 255 - random.next(2) as u8 * 100));
            paint::shadow(s, Area::new(0.0, 0.0, size, size), Corners::round(3.0), size / 7.0, INK, None);
            paint::fill(s, Area::new(-size, 0.0, 2.0 * size, size), Corners::round(size / 3.0), INK, Style::opacity(90));
        })));
        assert!(said.is_ok(), "round {round}: {matrix:?} at {size}, {clip:?}, {glyphs:?}");
        slowest = slowest.max((one.elapsed(), round));
    }
    println!("{count} in {:?}, the slowest {slowest:?}", from.elapsed());
    assert!(slowest.0 < Duration::from_secs(5), "{slowest:?}");
}

#[test]
fn a_costly_glyph_is_drawn_smaller_and_kept() {
    let _alone = ALONE.lock();
    // Gradients between two circles, one over the other, over all of a large glyph.
    fn color(_: u32) -> Option<Colored<'static>> {
        let paint = || Paint::Radial { from: ([30.0, 30.0], 0.0), to: ([50.0, 50.0], 90.0), stops: stops(), extend: Extend::Pad };
        Some(Colored::Acts((0..40).map(|_| Act::Fill { path: Some(square(0.0, 100.0)), paint: paint(), matrix: SAME }).collect(), [0.0, 0.0, 100.0, 100.0]))
    }
    let font = Made::new(color, |_, _| Ok(()));
    let glyph = [Glyph { id: 1, x: 0.0, y: 2000.0 }];
    let (mut all, mut times) = (Vec::new(), Vec::new());
    for _ in 0..4 {
        let from = Instant::now();
        all = drawn(2000, 2000, |s| draw_glyphs(s, &font, 2000.0, &glyph, INK));
        times.push(from.elapsed());
    }
    println!("first {:?}, then {:?}: {:?}", times[0], times[3], gpu::counters());
    assert_eq!(font.asked.load(Relaxed), 1);
    // Blue at the far corner, and red where the small circle is.
    let (near, far) = (all[1400 * 2000 + 600], all[10 * 2000 + 1990]);
    assert!(near[0] > 200 && near[2] < 60 && far[2] > 150 && far[0] < 100, "{near:?} {far:?}");
    // What is not to be seen is not made at all.
    let other = Made::new(color, |_, _| Ok(()));
    drawn(100, 100, |s| draw_glyphs(s, &other, 20.0, &[Glyph { id: 1, x: 5000.0, y: 50.0 }, Glyph { id: 1, x: 50.0, y: -5000.0 }], INK));
    assert_eq!(other.asked.load(Relaxed), 0);
}

/// The outline of a box that goes round it in `count` curves, each of them a little beside its edge.
fn wavy([x, y, w, h]: [f32; 4], count: usize, beside: f32) -> Path {
    let corners = [[x, y], [x + w, y], [x + w, y + h], [x, y + h], [x, y]];
    let mut path = Path::new();
    path.move_to(x, y);
    for side in 0..4 {
        let ([ax, ay], [bx, by]) = (corners[side], corners[side + 1]);
        let many = count / 4 + usize::from(side < count % 4);
        let at = |i: f32| [ax + (bx - ax) * i / many as f32, ay + (by - ay) * i / many as f32];
        for i in 0..many {
            let p = [1.0, 2.0].map(|part| at(i as f32 + part / 3.0)).map(|[x, y]| [x + beside * (by - ay).signum() * (ay != by) as i32 as f32, y + beside * (ax != bx) as i32 as f32]);
            path.cubic_to(p[0], p[1], at(i as f32 + 1.0));
        }
    }
    path.close();
    path
}

#[test]
fn a_color_glyph_of_too_many_curves_has_its_outline() {
    let _alone = ALONE.lock();
    fn color(_: u32) -> Option<Colored<'static>> {
        let all = wavy([0.0, 0.0, 80.0, 80.0], 32_769, 4.0);
        assert!(all.steps.len() < 65_536);
        Some(Colored::Acts(vec![Act::Fill { path: Some(square(0.0, 5.0)), paint: Paint::Color([0, 0, 0, 255]), matrix: SAME }, Act::Fill { path: Some(all), paint: Paint::Color([0, 0, 0, 255]), matrix: SAME }], [0.0, 0.0, 100.0, 100.0]))
    }
    for size in [40.0, 300.0, 900.0] {
        let glyph = [Glyph { id: 1, x: 20.0, y: 950.0 }];
        let outline: fn(u32, &mut Path) -> Result<(), libfont::FontError> = |_, path| { *path = square(0.0, 90.0); Ok(()) };
        let want = drawn(1000, 1000, |s| draw_glyphs(s, &Made::new(|_| None, outline), size, &glyph, INK));
        let font = Made::new(color, outline);
        assert!(drawn(1000, 1000, |s| draw_glyphs(s, &font, size, &glyph, INK)) == want, "at {size}");
        let asked = font.asked.load(Relaxed);
        assert!(drawn(1000, 1000, |s| draw_glyphs(s, &font, size, &glyph, INK)) == want, "at {size}");
        // A letter of that size is made each time, but its colors are not tried again.
        assert!(font.asked.load(Relaxed) - asked <= 1, "at {size}");
    }
}

#[test]
fn an_outline_is_drawn_or_its_caller_is_told() {
    let _alone = ALONE.lock();
    const SIDE: usize = 300;
    let stops = [Stop { at: 0.0, color: Rgba::new(0, 0, 90, 255) }, Stop { at: 1.0, color: Rgba::new(9, 99, 9, 255) }];
    let count: usize = std::env::var("ROUNDS").ok().and_then(|n| n.parse().ok()).unwrap_or(150);
    let mut random = Random(7);
    let mut said = std::collections::BTreeMap::<(usize, String), usize>::new();
    for round in 0..count {
        let kind = round % 5;
        let size = [20.0, 110.0, 250.0][random.next(3) as usize];
        let (left, top) = (5 + random.next(40) as i32, 5 + random.next(40) as i32);
        let place = [left as f32, top as f32, size, size];
        let mut path = match kind {
            // As many lines as there may be, and some more or less.
            0 => wavy(place, 65_530 + random.next(12) as usize, 0.0),
            1 => wavy(place, 2_000 + random.next(34_000) as usize, 0.1 + random.next(3) as f32 * 0.3),
            // Lines across the box and back, which take nothing from it: more work with each.
            _ => {
                let mut path = Path::new();
                path.move_to(place[0], place[1]);
                for _ in 0..10f64.powf(random.part() * 4.5) as u32 {
                    path.line_to(place[0] + size * random.part() as f32, place[1] + size);
                    path.line_to(place[0], place[1]);
                }
                for p in [[size, 0.0], [size, size], [0.0, size]] { path.line_to(place[0] + p[0], place[1] + p[1]); }
                path.close();
                path
            }
        };
        if kind == 4 {
            let wrong = [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, f32::MAX][random.next(4) as usize];
            path.line_to(10.0, wrong);
            path.close();
        }
        let fill = match random.next(3) { 0 => Fill::Color(Rgba::new(0, 0, 0, 255)), 1 => Fill::Color(Rgba::new(0, 40, 0, 255)), _ => Fill::Linear { from: [0.0, 0.0], to: [300.0, 0.0], stops: &stops, repeat: false } };
        let style = [Style::PLAIN, Style::opacity(240), Style::blend(blend::MULTIPLY)][random.next(3) as usize];
        let mut answer = Ok(());
        let all = drawn(SIDE, SIDE, |s| answer = fill_path(s, &path, Rule::NonZero, fill, style));
        *said.entry((kind, format!("{answer:?}"))).or_default() += 1;
        for (i, p) in all.iter().enumerate() {
            let (x, y) = ((i % SIDE) as i32, (i / SIDE) as i32);
            let far = |v: i32, from: i32| if v < from - 2 || v > from + size as i32 + 1 { Some(false) } else if v > from + 1 && v < from + size as i32 - 2 { Some(true) } else { None };
            // The edges themselves are left aside.
            let inside = match (far(x, left), far(y, top)) { (Some(false), _) | (_, Some(false)) => false, (Some(true), Some(true)) => true, _ if answer.is_err() => false, _ => continue };
            let dark = p[0] < 60 && p[2] < 110;
            assert_eq!(dark, inside && answer.is_ok(), "round {round}, kind {kind}: {answer:?}, {p:?} at {x}, {y} of {place:?}, {} steps", path.steps.len());
        }
    }
    println!("{said:#?}");
    for kind in 0..4 {
        let of = |good: bool| said.iter().filter(|(k, _)| k.0 == kind && (k.1 == "Ok(())") == good).map(|(_, n)| n).sum::<usize>();
        assert!(of(true) > 0 && of(false) > 0, "kind {kind} is on one side of its limit alone");
    }
}

#[test]
fn several_large_letters_are_drawn_as_each_alone() {
    let _alone = ALONE.lock();
    let font = Made::new(|_| None, |glyph, path| { *path = if glyph == 1 { square(0.0, 90.0) } else { comb(5) }; Ok(()) });
    let all = [Glyph { id: 1, x: 10.0, y: 420.0 }, Glyph { id: 2, x: 420.0, y: 420.0 }, Glyph { id: 1, x: 830.0, y: 410.0 }, Glyph { id: 2, x: 15.0, y: 850.0 }];
    let want = drawn(1300, 900, |s| for g in all { draw_glyphs(s, &font, 400.0, &[g], INK) });
    assert!(want.iter().filter(|p| p[0] == 200).count() > 200_000);
    assert!(drawn(1300, 900, |s| draw_glyphs(s, &font, 400.0, &all, INK)) == want);
}

#[test]
fn no_two_fonts_have_one_number() {
    let _alone = ALONE.lock();
    let bytes = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/../../fonts/DejaVuSans.ttf")).unwrap();
    let mut all: Vec<u64> = Vec::new();
    for i in 0..40 {
        let font = libgfx::ttf_font::Font::parse(&bytes).unwrap();
        assert_eq!(font.slanted().id(), font.slanted().id());
        all.extend([font.id(), font.slanted().id()]);
        // The fonts of `libshape` take theirs from here.
        for _ in 0..i % 3 { all.push(next_id()); }
    }
    let count = all.len();
    all.sort_unstable();
    all.dedup();
    assert_eq!(all.len(), count);
}

#[test]
fn a_path_and_a_clip_of_any_numbers_are_no_error() {
    let _alone = ALONE.lock();
    let stops = [Stop { at: 0.0, color: INK }, Stop { at: 1.0, color: Rgba::new(0, 0, 255, 255) }];
    for v in [0.0001f32, 1.0, 1e4, 1e7, 1e20, 1e38, f32::INFINITY, f32::NAN] {
        drawn(64, 64, |s| {
            let area = Area::new(-v, 3.0, 2.0 * v, v);
            for fill in [Fill::Color(INK), Fill::Linear { from: [-v, 0.0], to: [v, v], stops: &stops, repeat: true }, Fill::Radial { center: [v, 0.0], radii: [v, 0.0], stops: &stops[1..], repeat: true }, Fill::Conic { center: [v, 1.0], start: v, stops: &stops, repeat: true }] {
                paint::fill_with(s, area, Corners([[v, 1.0]; 4]), fill, Style::PLAIN);
                let said = fill_path(s, &Path::polygon(&[[-v, 0.0], [v, 1.0], [5.0, v]]), Rule::NonZero, fill, Style::opacity(99));
                assert!(!(v <= 1e7) || said.is_ok(), "{v}: {said:?}");
            }
            paint::shadow(s, area, Corners::round(v), v, INK, Some((area, Corners::SQUARE)));
            paint::inner_shadow(s, area, Corners::round(v), (Area::new(1.0, 1.0, v, v), Corners::round(2.0)), v, INK);
            for (area, v) in [(Area::new(3.0, 3.0, 20.0, 20.0), v), (Area::new(3.0, 3.0, v, 20.0), 2.0)] {
                paint::shadow(s, area, Corners::round(4.0), v, INK, None);
                paint::inner_shadow(s, Area::new(0.0, 0.0, 40.0, 40.0), Corners::SQUARE, (area, Corners::round(4.0)), v, INK);
            }
            s.blur_behind(area, Corners::round(v), v);
            s.push_round_clip(area, Corners::round(v));
            paint::fill(s, Area::new(0.0, 0.0, 64.0, 64.0), Corners::SQUARE, INK, Style::PLAIN);
            s.pop_clip();
        });
    }
}
