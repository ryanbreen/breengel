//! What the calls of libgfx take over a small window and a large one: `cargo test --release -p breengel-suite --test costs
//! -- --ignored --nocapture`. Each line is the best of some frames, from the first call to the end of the device's work.

use std::time::Instant;

use libgfx::color::Color;
use libgfx::shapes;
use libgfx::surface::{Format, Surface};

const SIZES: [(usize, usize); 2] = [(800, 600), (5120, 2880)];

/// The best of some frames, in milliseconds, and the submissions of one.
fn time(s: &mut Surface, mut frame: impl FnMut(&mut Surface, u32)) -> (f64, u64) {
    let mut best = f64::MAX;
    let mut sent = 0;
    for turn in 0..24 {
        let before = breengel_system::gpu::counters().submissions;
        let began = Instant::now();
        s.batch(|s| frame(s, turn));
        s.wait().expect("a frame");
        best = best.min(began.elapsed().as_secs_f64() * 1e3);
        sent = breengel_system::gpu::counters().submissions - before;
    }
    assert_eq!(s.error(), None);
    (best, sent)
}

#[test]
#[ignore = "a measurement, of several seconds"]
fn what_shapes_over_a_whole_window_take() {
    type Draw = fn(&mut Surface, i32, i32, u8);
    let list: [(&str, Draw); 6] = [
        ("a rectangle", |s, w, h, c| shapes::fill_rect(s, 0, 0, w, h, Color::rgb(c, 2, 3))),
        ("a gradient", |s, w, h, c| shapes::gradient_v(s, 0, 0, w, h, Color::rgb(c, 2, 3), Color::rgb(3, 200, c))),
        ("a line", |s, w, h, c| shapes::draw_line(s, 0, 0, w - 1, h - 1, Color::rgb(c, 2, 3))),
        ("a circle", |s, w, h, c| shapes::fill_circle(s, w / 2, h / 2, h / 2, Color::rgb(c, 2, 3))),
        ("a rounded rectangle", |s, w, h, c| shapes::rounded_rect(s, 0, 0, w, h, 40, Color::rgb(c, 2, 3))),
        ("all five", |s, w, h, c| {
            shapes::gradient_v(s, 0, 0, w, h, Color::rgb(c, 2, 3), Color::rgb(3, 200, c));
            shapes::rounded_rect(s, 9, 9, w - 18, h - 18, 40, Color::rgb(c, 2, 3));
            shapes::fill_circle(s, w / 2, h / 2, h / 2, Color::rgb(c, 200, 3));
            shapes::draw_line(s, 0, 0, w - 1, h - 1, Color::rgb(c, 2, 3));
        }),
    ];
    for (w, h) in SIZES {
        let mut s = Surface::new(w, h, Format::BGRX).expect("a surface");
        for (what, draw) in &list {
            let (ms, sent) = time(&mut s, |s, turn| draw(s, w as i32, h as i32, turn as u8));
            println!("{w} x {h}: {what}: {ms:.2} ms, {sent} submissions");
        }
    }
}

/// Everything that `libgfx::paint` and `glyphs` have, one by one over the whole window, and then a page of all.
#[test]
#[ignore = "a measurement, of several seconds"]
fn what_paints_over_a_whole_window_take() {
    use libgfx::blit::{Layout, Texture};
    use libgfx::glyphs::{draw_glyphs, fill_path, Glyph, Rule};
    use libgfx::matrix::Matrix;
    use libgfx::paint::{self, blend, Area, Corners, Fill, Filter, Rgba, Stop, Style};
    use libgfx::surface::Rect;

    let bytes = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/../../fonts/DejaVuSans.ttf")).expect("a font");
    let font = libgfx::ttf_font::Font::parse(&bytes).expect("a font");
    let side = 1024usize;
    let pixels: Vec<u8> = (0..side * side).flat_map(|i| [(i % side / 4) as u8, (i / side / 4) as u8, 90, 255]).collect();
    let picture = Texture::from_pixels(side, side, &pixels, 4 * side, Layout::Bgra).expect("a picture");
    let stops = [Stop { at: 0.0, color: Rgba::new(250, 240, 230, 255) }, Stop { at: 0.4, color: Rgba::new(200, 220, 255, 255) }, Stop { at: 1.0, color: Rgba::new(90, 90, 200, 255) }];
    let whole = |w: i32, h: i32| Area::new(0.0, 0.0, w as f32, h as f32);
    let all = |w: i32, h: i32| Rect { x: 0, y: 0, w, h };
    let linear = |w: i32, h: i32| Fill::Linear { from: [0.0, 0.0], to: [w as f32, h as f32], stops: &stops, repeat: false };
    let page = |s: &mut Surface, w: i32, h: i32, turn: u8| {
        paint::fill_with(s, whole(w, h), Corners::SQUARE, linear(w, h), Style::PLAIN);
        let unit = w as f32 / 1280.0;
        let scroll = f32::from(turn % 8);
        for card in 0..12 {
            let (x, y) = (40.0 * unit + (card % 4) as f32 * 300.0 * unit, 30.0 * unit + (card / 4) as f32 * 230.0 * unit - scroll);
            let (area, round) = (Area::new(x, y, 280.0 * unit, 210.0 * unit), Corners::round(12.0 * unit));
            paint::shadow(s, Area { y: y + 6.0 * unit, ..area }, round, 12.0 * unit, Rgba::new(0, 0, 0, 90), Some((area, round)));
            paint::fill(s, area, round, Rgba::new(255, 255, 255, 255), Style::PLAIN);
            s.push_round_clip(area, round);
            paint::picture(s, &picture, Area::new(x, y, 280.0 * unit, 90.0 * unit), Style::PLAIN);
            s.pop_clip();
            paint::ring(s, (area, round), (Area::new(x + unit, y + unit, 278.0 * unit, 208.0 * unit), Corners::round(11.0 * unit)), Rgba::new(0, 0, 0, 40).into(), Style::PLAIN);
            let text: Vec<Glyph> = (0..320).map(|i| Glyph {
                id: 68 + (i * 7 % 26), x: x + 10.0 * unit + (i % 40) as f32 * 6.6 * unit, y: y + 106.0 * unit + (i / 40) as f32 * 13.0 * unit,
            }).collect();
            draw_glyphs(s, &font, 11.0 * unit, &text, Rgba::new(20, 20, 40, 255));
        }
        // A bar of glass, and something that fades.
        s.blur_behind(Area::new(0.0, 0.0, w as f32, 40.0 * unit), Corners::SQUARE, 10.0 * unit);
        s.group(Rect { x: w / 3, y: h / 3, w: w / 3, h: h / 3 }, Style::opacity(200), &[], |s| {
            paint::fill(s, Area::new(w as f32 / 3.0, h as f32 / 3.0, w as f32 / 3.0, h as f32 / 3.0), Corners::round(20.0), Rgba::new(40, 44, 60, 255), Style::PLAIN);
        });
    };
    type Draw<'a> = Box<dyn Fn(&mut Surface, i32, i32, u8) + 'a>;
    let list: Vec<(&str, Draw)> = vec![
        ("a linear gradient at an angle", Box::new(|s, w, h, _| paint::fill_with(s, whole(w, h), Corners::SQUARE, linear(w, h), Style::PLAIN))),
        ("a radial one in round corners", Box::new(|s, w, h, _| paint::fill_with(s, whole(w, h), Corners::round(40.0), Fill::Radial { center: [w as f32 / 2.0, h as f32 / 2.0], radii: [w as f32, h as f32], stops: &stops, repeat: false }, Style::PLAIN))),
        ("a conic one", Box::new(|s, w, h, _| paint::fill_with(s, whole(w, h), Corners::SQUARE, Fill::Conic { center: [w as f32 / 2.0, h as f32 / 2.0], start: 0.0, stops: &stops, repeat: false }, Style::PLAIN))),
        ("a picture, larger", Box::new(|s, w, h, _| paint::picture(s, &picture, whole(w, h), Style::opacity(180)))),
        ("the same under a round clip", Box::new(|s, w, h, _| { s.push_round_clip(whole(w, h), Corners::round(60.0)); paint::picture(s, &picture, whole(w, h), Style::PLAIN); s.pop_clip(); })),
        ("the same turned", Box::new(|s, w, h, turn| { s.push_matrix(&Matrix::rotate(f64::from(turn) / 1000.0)); paint::picture(s, &picture, whole(w, h), Style::PLAIN); s.pop_matrix(); })),
        ("a color, multiplied", Box::new(|s, w, h, _| paint::fill(s, whole(w, h), Corners::SQUARE, Rgba::new(250, 250, 250, 255), Style::blend(blend::MULTIPLY)))),
        ("a shadow of round corners", Box::new(|s, w, h, _| paint::shadow(s, Area::new(60.0, 60.0, w as f32 - 120.0, h as f32 - 120.0), Corners::round(30.0), 20.0, Rgba::new(0, 0, 0, 120), None))),
        ("a path of 5 lines", Box::new(|s, w, h, _| {
            let (w, h) = (w as f32, h as f32);
            fill_path(s, &libfont::path::Path::polygon(&[[w / 2.0, 0.0], [w * 0.8, h], [0.0, h * 0.4], [w, h * 0.4], [w * 0.2, h]]), Rule::EvenOdd, Rgba::new(90, 9, 9, 200).into(), Style::PLAIN).unwrap();
        })),
        ("a group with opacity", Box::new(|s, w, h, _| s.group(all(w, h), Style::opacity(128), &[], |s| shapes::fill_rect(s, 10, 10, w - 20, h - 20, Color::rgb(9, 9, 9))))),
        ("a blur of 3", Box::new(|s, w, h, _| s.group(all(w, h), Style::PLAIN, &[Filter::Blur(3.0)], |s| shapes::fill_rect(s, 90, 90, w - 180, h - 180, Color::rgb(9, 9, 9))))),
        ("a blur of 60", Box::new(|s, w, h, _| s.group(all(w, h), Style::PLAIN, &[Filter::Blur(60.0)], |s| shapes::fill_rect(s, 90, 90, w - 180, h - 180, Color::rgb(9, 9, 9))))),
        ("a whole page: 12 cards, 3,840 glyphs, glass, and a group", Box::new(page)),
    ];
    for (w, h) in SIZES {
        let mut s = Surface::new(w, h, Format::BGRX).expect("a surface");
        for (what, draw) in &list {
            let (ms, sent) = time(&mut s, |s, turn| draw(s, w as i32, h as i32, turn as u8));
            println!("{w} x {h}: {what}: {ms:.2} ms, {sent} submissions");
        }
    }
}
