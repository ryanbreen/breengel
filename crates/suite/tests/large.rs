//! Every drawing call of libgfx and libbui at the sizes of a window, from one pixel to 8K: the device takes each of
//! them, and its pixels are the reference renderer's. A call that the reference renderer does not have gives the
//! pixels of the same call drawn a small clip at a time, which is never cut into bands.
//!
//! `cargo test --release -p breengel-suite --test large -- --nocapture` says how long each call took. It runs for some
//! minutes, most of them for symbols and outlines as large as a window, whose coverage is made once and then kept.

use std::time::Instant;

use libbui::{drawing, widget, Theme};
use libgfx::blit::{self, Source};
use libgfx::color::Color;
use libgfx::surface::{Format, Rect, Surface};
use libgfx::symbols::Symbol;
use libgfx::ttf_font::{self, CachedFont, CellGlyph, Font, TextRun};
use libgfx::{bitmap_font, font, shapes, smooth};
use libgfx_ref as cpu;
use libgfx_ref::framebuf::FrameBuf;

const SIZES: [(usize, usize); 4] = [(1, 1), (800, 600), (5120, 2880), (7680, 4320)];
const SANS: &[u8] = include_bytes!("../../../fonts/DejaVuSans.ttf");
const PAPER: Color = Color::rgb(28, 60, 90);
const INK: Color = Color::rgb(230, 120, 40);

/// A window's pixels from each renderer.
struct Window {
    w: i32,
    h: i32,
    device: Surface,
    tiled: Surface,
    reference: FrameBuf,
    got: Vec<u8>,
    want: Vec<u8>,
}

impl Window {
    fn new(w: usize, h: usize) -> Window {
        Window {
            w: w as i32,
            h: h as i32,
            device: Surface::new(w, h, Format::BGRX).unwrap(),
            tiled: Surface::new(w, h, Format::BGRX).unwrap(),
            reference: FrameBuf::new(w, h, cpu::framebuf::Format::BGRX).unwrap(),
            got: vec![0; w * h * 4],
            want: vec![0; w * h * 4],
        }
    }

    /// Draw on the device, which must take it, say how long it took, and read its pixels.
    fn draw(&mut self, what: &str, f: impl FnOnce(&mut Surface)) {
        self.device.clear(PAPER);
        self.device.wait().unwrap();
        let start = Instant::now();
        f(&mut self.device);
        let done = self.device.wait();
        println!("{:>5} x {:<5} {:>9.2} ms  {what}", self.w, self.h, start.elapsed().as_secs_f64() * 1e3);
        assert_eq!(done, Ok(()), "{what} at {} x {}", self.w, self.h);
        self.device.read(&mut self.got, self.w as usize * 4).unwrap();
    }

    fn same(&self, what: &str, want: &[u8]) {
        let paper = [PAPER.b, PAPER.g, PAPER.r, 255];
        assert!(self.w == 1 || want.chunks_exact(4).any(|p| p != paper), "{what} at {} x {} draws nothing", self.w, self.h);
        if let Some(n) = self.got.chunks_exact(4).zip(want.chunks_exact(4)).position(|(a, b)| a != b) {
            panic!("{what} at {} x {}: pixel ({}, {}) is {:?}, not {:?}", self.w, self.h,
                n % self.w as usize, n / self.w as usize, &self.got[n * 4..n * 4 + 4], &want[n * 4..n * 4 + 4]);
        }
    }

    /// The device and the reference renderer draw the same.
    fn both(&mut self, what: &str, f: impl FnOnce(&mut Surface), g: impl FnOnce(&mut FrameBuf)) {
        self.draw(what, f);
        self.reference.clear(PAPER);
        g(&mut self.reference);
        self.same(what, self.reference.memory());
    }

    /// The device draws the same at once and in clips of `tile`.
    fn alone(&mut self, what: &str, tile: (i32, i32), f: impl Fn(&mut Surface)) {
        self.draw(what, &f);
        self.tiled.clear(PAPER);
        for y in (0..self.h).step_by(tile.1 as usize) {
            for x in (0..self.w).step_by(tile.0 as usize) {
                self.tiled.push_clip(Rect::new(x, y, tile.0, tile.1));
                f(&mut self.tiled);
                self.tiled.pop_clip();
            }
        }
        self.tiled.wait().unwrap();
        self.tiled.read(&mut self.want, self.w as usize * 4).unwrap();
        self.same(what, &self.want);
    }
}

/// A `w` x `h` picture with transparent, opaque, and half transparent pixels, on the device and for the reference.
fn picture(w: usize, h: usize) -> (Surface, FrameBuf) {
    let mut picture = Surface::new(w, h, Format::BGRA_PREMULTIPLIED).unwrap();
    let (w32, h32) = (w as i32, h as i32);
    shapes::shade(&mut picture, 0, 0, w32, h32, INK, 120);
    let step = (w32 / 16).max(1);
    let rects: Vec<Rect> = (0..16).map(|n| Rect::new(n * step, n * h32 / 16, step / 2 + 1, h32)).collect();
    shapes::fill_rects(&mut picture, &rects[..8], Color::rgb(20, 200, 90));
    shapes::clear_rects(&mut picture, &rects[8..]);
    shapes::shade(&mut picture, w32 / 3, 0, w32 / 3, h32, Color::rgb(90, 10, 200), 60);
    picture.wait().unwrap();
    let mut bytes = vec![0; w * h * 4];
    picture.read(&mut bytes, w * 4).unwrap();
    (picture, FrameBuf::over(bytes, w, h, w * 4, cpu::framebuf::Format::BGRA_PREMULTIPLIED).unwrap())
}

fn shapes_of(win: &mut Window) {
    let (w, h) = (win.w, win.h);
    let (x, y, r) = (w / 2, h / 2, (w.min(h) - 1) / 2);
    macro_rules! both { ($name:literal, $module:ident :: $call:ident, $($arg:expr),*) => {
        win.both($name, |fb| $module::$call(fb, $($arg),*), |fb| cpu::$module::$call(fb, $($arg),*))
    } }
    win.both("clear", |fb| fb.clear(INK), |fb| fb.clear(INK));
    win.both("put_pixel", |fb| fb.put_pixel(w as usize - 1, h as usize - 1, INK), |fb| fb.put_pixel(w as usize - 1, h as usize - 1, INK));
    both!("fill_rect", shapes::fill_rect, 0, 0, w, h, INK);
    both!("draw_rect", shapes::draw_rect, 0, 0, w, h, INK);
    both!("draw_line, down", shapes::draw_line, 0, 0, w - 1, h - 1, INK);
    both!("draw_line, up", shapes::draw_line, 0, h - 1, w - 1, 0, INK);
    both!("fill_circle", shapes::fill_circle, x, y, r, INK);
    both!("fill_circle, past the edges", shapes::fill_circle, x, y, w * 9 / 16, INK);
    both!("draw_circle", shapes::draw_circle, x, y, r, INK);
    both!("draw_circle, past the edges", shapes::draw_circle, x, y, w * 9 / 16, INK);
    both!("rounded_rect", shapes::rounded_rect, 0, 0, w, h, 24, INK);
    both!("rounded_rect, half round", shapes::rounded_rect, 0, 0, w, h, h / 2, INK);
    both!("gradient_v", shapes::gradient_v, 0, 0, w, h, INK, Color::rgb(3, 200, 255));
    both!("shade", shapes::shade, 0, 0, w, h, Color::BLACK, 120);
    both!("shade_rounded", shapes::shade_rounded, 0, 0, w, h, 24, [0; 4], Color::BLACK, 120);
    let halves = [Rect::new(0, 0, w, h / 2), Rect::new(0, h / 2, w, h - h / 2)];
    win.both("fill_rects", |fb| shapes::fill_rects(fb, &halves, INK), |fb| cpu::shapes::fill_rect(fb, 0, 0, w, h, INK));
}

fn pictures_of(win: &mut Window) {
    let (w, h) = (win.w, win.h);
    let (device, reference) = picture(w as usize, h as usize);
    win.both("blit", |fb| blit::blit(fb, &device, 0, 0), |fb| cpu::blit::blit(fb, &reference, 0, 0));
    win.both("blit_over", |fb| blit::blit_over(fb, &device, 0, 0), |fb| cpu::blit::blit_over(fb, &reference, 0, 0));
    win.both("blit_straight", |fb| blit::blit_straight(fb, &device, 0, 0), |fb| cpu::blit::blit_straight(fb, &reference, 0, 0));
    let halves = [(Rect::new(0, 0, w, h / 2), (0, 0)), (Rect::new(0, h / 2, w, h - h / 2), (0, h / 2))];
    win.both("blit_parts", |fb| blit::blit_parts(fb, &device, &halves, 1), |fb| cpu::blit::blit(fb, &reference, 0, 0));
    win.both("blit_over_parts", |fb| blit::blit_over_parts(fb, &device, &halves), |fb| cpu::blit::blit_over(fb, &reference, 0, 0));
    // A picture of few pixels is shrunk whole, and one of an 8K window to a pixel whose mean costs the most of all.
    win.alone("blit_stretched, smaller", (512, 64), |fb| {
        blit::blit_stretched(fb, &device, Rect::new(0, 0, (w * 3 / 4).max(1), (h * 3 / 4).max(1)), Rect::new(0, 0, w, h));
    });
    win.alone("blit_stretched, to 8 x 5", ((w / 8).max(1), (h / 5).max(1)), |fb| {
        for n in 0..40 {
            fb.push_clip(Rect::new(n % 8 * (w / 8), n / 8 * (h / 5), w / 8, h / 5));
            blit::blit_stretched(fb, &device, Rect::new(n % 8 * (w / 8), n / 8 * (h / 5), 1, 1), Rect::new(0, 0, w, h));
            fb.pop_clip();
        }
    });
    win.alone("blit_stretched, to a row of 9", (1, 1.max(h / 2)), |fb| {
        // The clip of one column is the clip of one pixel of the row; past it nothing is drawn.
        if fb.clip().x < 9 { blit::blit_stretched(fb, &device, Rect::new(0, 0, 9, 7), Rect::new(0, 0, w, h)); }
    });
    let (device, reference) = picture((w as usize).div_ceil(2), (h as usize).div_ceil(2));
    let (from, to) = (Rect::new(0, 0, device.width() as i32, device.height() as i32), Rect::new(0, 0, device.width() as i32 * 2, device.height() as i32 * 2));
    win.both("blit_scaled", |fb| blit::blit_scaled(fb, &device, 0, 0, 2), |fb| cpu::blit::blit_scaled(fb, &reference, 0, 0, 2));
    win.both("blit_parts, scaled", |fb| blit::blit_parts(fb, &device, &[(to, (0, 0))], 2), |fb| cpu::blit::blit_scaled(fb, &reference, 0, 0, 2));
    // A larger picture keeps the source's own fourth byte, so this one is of an opaque source.
    let mut opaque = Surface::new(device.width(), device.height(), Format::BGRX).unwrap();
    blit::blit(&mut opaque, &device, 0, 0);
    let device = opaque;
    win.both("blit_stretched, larger", |fb| blit::blit_stretched(fb, &device, to, from), |fb| cpu::blit::blit_scaled(fb, &reference, 0, 0, 2));
}

fn text_of(win: &mut Window) {
    let (w, h) = (win.w, win.h);
    let scale = (w / 5).max(1) as usize;
    win.both("font::draw_char", |fb| font::draw_char(fb, b'M', 0, 0, INK, scale), |fb| cpu::font::draw_char(fb, b'M', 0, 0, INK, scale));
    let scale = (w / 24).max(1) as usize;
    win.both("font::draw_text", |fb| font::draw_text(fb, b"BEAM", 0, 0, INK, scale), |fb| cpu::font::draw_text(fb, b"BEAM", 0, 0, INK, scale));
    let line: Vec<u8> = (0..(w as usize / 16).max(1)).map(|n| b'!' + (n % 90) as u8).collect();
    win.both("bitmap_font::draw_text_at",
        |fb| for y in (0..h as usize).step_by(32) { bitmap_font::draw_text_at(fb, &line, 0, y, INK, bitmap_font::RasterHeight::Size32) },
        |fb| for y in (0..h as usize).step_by(32) { cpu::bitmap_font::draw_text_at(fb, &line, 0, y, INK, cpu::bitmap_font::RasterHeight::Size32) });

    let mut device = CachedFont::with_default_cache(Font::parse(SANS).unwrap());
    let mut reference = cpu::ttf_font::CachedFont::new(cpu::ttf_font::Font::parse(SANS).unwrap(), 256);
    let size = (h as f32 * 0.9).clamp(12.0, 1024.0);
    let text = "BreenGL at 8K";
    win.both("ttf_font::draw_text", |fb| { ttf_font::draw_text(fb, &mut device, text, 0, 0, size, INK); },
        |fb| { cpu::ttf_font::draw_text(fb, &mut reference, text, 0, 0, size, INK); });
    win.both("ttf_font::draw_text_subpixel", |fb| { ttf_font::draw_text_subpixel(fb, &mut device, text, 0, 0, size, INK); },
        |fb| { cpu::ttf_font::draw_text_subpixel(fb, &mut reference, text, 0, 0, size, INK); });
    // A window full of lines, as an editor draws.
    let words = "The quick brown fox jumps over the lazy dog, and then it sleeps. ".repeat(w as usize / 400 + 1);
    let (rows, clip) = (h / 24 + 1, Rect::new(0, 0, w, h));
    let run = |n| TextRun { bytes: words.as_bytes(), x: 0, y: n * 24, size: 18.0, fg: INK, clip };
    let same = |n| cpu::ttf_font::TextRun { bytes: words.as_bytes(), x: 0, y: n * 24, size: 18.0, fg: INK, clip: cpu::framebuf::Rect::new(0, 0, w, h) };
    win.both("ttf_font::draw_runs", |fb| ttf_font::draw_runs(fb, &mut device, &(0..rows).map(run).collect::<Vec<_>>()),
        |fb| cpu::ttf_font::draw_runs(fb, &mut reference, &(0..rows).map(same).collect::<Vec<_>>()));
    for (name, size, cell_w, cell_h) in [("ttf_font::draw_cells", 22.0, 14, 28), ("ttf_font::draw_cells, one of 1024", 1024.0, 900, 1200)] {
        let (columns, rows) = ((w / cell_w + 1).min(600), h / cell_h + 1);
        let cells: Vec<CellGlyph> = (0..columns * rows)
            .map(|n| CellGlyph { ch: (b'!' + (n % if cell_w == 14 { 90 } else { 7 }) as u8) as char, x: n % columns * cell_w, y: n / columns * cell_h, fg: INK }).collect();
        win.both(name, |fb| ttf_font::draw_cells(fb, &mut device, &cells, size, cell_w as usize, cell_h as usize), |fb| for cell in &cells {
            fb.push_clip(cpu::framebuf::Rect::new(cell.x, cell.y, cell_w, cell_h));
            cpu::ttf_font::draw_char(fb, &mut reference, cell.ch, cell.x, cell.y, size, cell.fg);
            fb.pop_clip();
        });
    }
}

/// What the reference renderer does not have: the smooth shapes, and the parts of a widget.
fn smooth_of(win: &mut Window) {
    let (w, h, side) = (win.w, win.h, win.w.min(win.h));
    let tile = (1024, 512);
    win.alone("smooth::disc", tile, |fb| smooth::disc(fb, 0, 0, side, INK));
    win.alone("smooth::cross", tile, |fb| smooth::cross(fb, 0, 0, side, side / 8 + 1, INK));
    win.alone("smooth::dash", tile, |fb| smooth::dash(fb, 0, 0, side, side / 2 + 1, INK));
    let (fw, fh) = (w as f32, h as f32);
    win.alone("smooth::outline", tile, |fb| {
        smooth::outline(fb, 0xB16_0000 | w as u64, 0, 0, w, h, || vec![vec![[0.0, fh / 2.0], [fw / 2.0, 0.0], [fw, fh / 2.0], [fw / 2.0, fh]]], INK);
    });
    win.alone("smooth::symbol", tile, |fb| smooth::symbol(fb, 0, 0, side, side / 10 + 1, Symbol::Command, INK));
    win.alone("smooth::rounded_rect", tile, |fb| smooth::rounded_rect(fb, 0, 0, w, h, 24, INK));
    win.alone("smooth::rounded_rect, half round", tile, |fb| smooth::rounded_rect(fb, 0, 0, w, h, h / 2, INK));
    let theme = Theme::light();
    // libbui's own units, of which a pixel holds one or two.
    let scale = win.device.ui_scale() as i32;
    let (lw, lh) = ((w + scale - 1) / scale, (h + scale - 1) / scale);
    let card = libbui::Rect::new(0, 0, lw, lh);
    let inner = libbui::Rect::new(20, 20, lw - 40, lh - 40);
    win.alone("drawing::key_symbol", tile, |fb| drawing::key_symbol(fb, 0, 0, (side / scale) as f32, 9.0, Symbol::Option, INK));
    win.alone("drawing::rounded_rect", tile, |fb| drawing::rounded_rect(fb, 0, 0, lw, lh, lh / 2, INK));
    win.alone("widget::draw_frame", tile, |fb| widget::draw_frame(fb, &card, &theme, INK, true));
    win.alone("group::draw_group", tile, |fb| widget::group::draw_group(fb, &card, &theme));
    win.alone("group::draw_tile", tile, |fb| widget::group::draw_tile(fb, &card, 30, INK));
    win.alone("group::draw_check", tile, |fb| widget::group::draw_check(fb, 0, 0, side, INK));
    win.alone("dialog::draw_backdrop", tile, |fb| widget::dialog::draw_backdrop(fb, libbui::Rect::new(0, 0, w, h), &theme));
    if w > 1 {
        win.alone("group::draw_floating", tile, |fb| widget::group::draw_floating(fb, &inner, &theme));
        win.alone("group::draw_focus_ring", tile, |fb| widget::group::draw_focus_ring(fb, &inner, 30, scale, &theme));
        win.alone("group::draw_rounded_edge", tile, |fb| widget::group::draw_rounded_edge(fb, &card, 30, INK, Color::BLACK, &theme));
        win.alone("dialog::draw_panel", tile, |fb| widget::dialog::draw_panel(fb, inner, &theme));
    }
}

/// One frame with each of the large shapes in it, sent together.
fn frame_of(win: &mut Window) {
    let (w, h) = (win.w, win.h);
    let (x, y, r) = (w / 2, h / 2, (w.min(h) - 1) / 2);
    win.both("a frame of a gradient, a rounded rectangle, two circles, and two lines",
        |fb| fb.batch(|fb| {
            shapes::gradient_v(fb, 0, 0, w, h, INK, PAPER);
            shapes::rounded_rect(fb, w / 20, h / 20, w - w / 10, h - h / 10, 24, Color::GRAY);
            shapes::fill_circle(fb, x, y, r, Color::BLUE);
            shapes::draw_circle(fb, x, y, r, Color::WHITE);
            shapes::draw_line(fb, 0, 0, w - 1, h - 1, INK);
            shapes::draw_line(fb, 0, h - 1, w - 1, 0, INK);
        }),
        |fb| {
            cpu::shapes::gradient_v(fb, 0, 0, w, h, INK, PAPER);
            cpu::shapes::rounded_rect(fb, w / 20, h / 20, w - w / 10, h - h / 10, 24, Color::GRAY);
            cpu::shapes::fill_circle(fb, x, y, r, Color::BLUE);
            cpu::shapes::draw_circle(fb, x, y, r, Color::WHITE);
            cpu::shapes::draw_line(fb, 0, 0, w - 1, h - 1, INK);
            cpu::shapes::draw_line(fb, 0, h - 1, w - 1, 0, INK);
        });
}

#[test]
fn every_call_draws_at_every_size_of_a_window() {
    for (w, h) in SIZES {
        let mut win = Window::new(w, h);
        shapes_of(&mut win);
        pictures_of(&mut win);
        text_of(&mut win);
        smooth_of(&mut win);
        frame_of(&mut win);
    }
}
