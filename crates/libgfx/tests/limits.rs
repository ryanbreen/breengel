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
        let mut number = |random: &mut Random| random.wide(-most, most);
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
                fill_path(s, &Path::polygon(&[[-v, 0.0], [v, 1.0], [5.0, v]]), Rule::NonZero, fill, Style::opacity(99));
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
