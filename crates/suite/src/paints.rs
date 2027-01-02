//! What `libgfx::paint` draws (docs/breengel.md section 26). Every expectation is computed here in 64-bit floats from
//! the definition: a shape's coverage by counting points inside it, a gradient by its formula, a blur and a shadow by
//! the sum over every pixel that counts, and a blend by W3C's formulas. They allow the error that section 26 states.

use crate::*;
use libfont::color::{Act, Colored, Extend, Paint, Stop as Part};
use libfont::path::{Outlines, Path, Step};
use libgfx::blit::{self, Layout, Texture};
use libgfx::glyphs::{self, Glyph, Rule};
use libgfx::matrix::Matrix;
use libgfx::paint::{self, blend, Area, Corners, Fill, Filter, Rgba, Stop, Style};
use libgfx::surface::{Format, Rect as Box, Surface};

pub const PAINT: &[Case] = &[
    case("coverage", "round, elliptic, and turned boxes cover what points inside them count", coverage),
    case("linear", "linear gradients at every angle, with many stops, and repeating", linear),
    case("radial-conic", "radial and conic gradients, and repeating ones that begin anywhere", radial_conic),
    case("pictures", "pictures from pixels of every layout, parts replaced, and drawn the same size, larger, and smaller", pictures),
    case("clips", "round and turned clips hold for every call, old ones too", clips),
    case("groups", "a group is put down as one picture, with its opacity", groups),
    case("blends", "every blend mode by its formula", blends),
    case("blurs", "a blur is the Gaussian's sum, at every size", blurs),
    case("shadows", "shadows of boxes, with and without round corners, outside and inside", shadows),
    case("text-in-groups", "text in a group leaves its coverage as alpha", text_in_groups),
    case("glyphs", "glyphs at each quarter of a pixel, turned, large, and with alpha", glyph_places),
    case("glyph-pages", "the glyphs that are kept stay within their pages, and come back right", glyph_pages),
    case("paths", "paths by both rules, with a color, a gradient, and a blend mode", paths),
    case("color-glyphs", "glyphs with colors of their own: layers, gradients of each kind, groups, and pictures", color_glyphs),
    case("whole-screen", "a page's paints over 5120 x 2880, in one part each", whole_screen),
];

type Px = [f64; 4];
const W: usize = 96;
const H: usize = 72;

fn surface(w: usize, h: usize, format: Format) -> Result<Surface, CaseError> {
    Surface::new(w, h, format).map_err(|e| CaseError(format!("a surface: {e:?}")))
}
/// A surface with this picture in it.
fn painted(w: usize, h: usize, alpha: bool, at: impl Fn(usize, usize) -> [u8; 4]) -> Result<Surface, CaseError> {
    let mut s = surface(w, h, if alpha { Format::BGRA_PREMULTIPLIED } else { Format::BGRX })?;
    let bytes: Vec<u8> = (0..w * h).flat_map(|i| at(i % w, i / w)).collect();
    let t = Texture::from_pixels(w, h, &bytes, 4 * w, Layout::Bgra).map_err(|e| CaseError(format!("{e:?}")))?;
    blit::blit(&mut s, &t, 0, 0);
    Ok(s)
}
/// Its pixels: blue, green, red, and alpha.
fn read(s: &Surface) -> Result<Vec<[u8; 4]>, CaseError> {
    if let Some(e) = s.error() {
        return Err(CaseError(format!("drawing {}", outcome(e))));
    }
    let mut bytes = vec![0; 4 * s.width() * s.height()];
    s.read(&mut bytes, 4 * s.width()).map_err(|e| CaseError(format!("reading {}", outcome(e))))?;
    remember_frame(&bytes, s.width(), s.height(), None);
    Ok(bytes.chunks_exact(4).map(|p| [p[0], p[1], p[2], p[3]]).collect())
}
fn near(what: &str, s: &Surface, by: f64, want: impl Fn(usize, usize) -> Px) -> CaseResult {
    let w = s.width();
    let mut worst = (0.0f64, String::new());
    for (i, got) in read(s)?.iter().enumerate() {
        let want = want(i % w, i / w);
        let off = (0..4).map(|c| (f64::from(got[c]) - want[c]).abs()).fold(0.0, f64::max);
        if off > worst.0 {
            worst = (off, format!("{what}: pixel ({},{}) is {got:?} where {want:.1?} was computed", i % w, i / w));
        }
    }
    println!("{what}: off by {:.2} at most", worst.0);
    ensure(worst.0 <= by, "26", worst.1)
}
fn premultiplied(c: Rgba) -> Px {
    let a = f64::from(c.a) / 255.0;
    [f64::from(c.b) * a, f64::from(c.g) * a, f64::from(c.r) * a, f64::from(c.a)]
}
/// `s` by `k` over an opaque or other `d`.
fn over(s: Px, k: f64, d: Px) -> Px {
    [0, 1, 2, 3].map(|c| s[c] * k + d[c] * (1.0 - s[3] * k / 255.0))
}
fn paper(x: usize, y: usize) -> [u8; 4] {
    [(x * 2 + 30) as u8, (y * 3 + 20) as u8, ((x + y) * 7 % 256) as u8, 255]
}
fn px(p: [u8; 4]) -> Px {
    p.map(f64::from)
}

/// Whether a point is in a box with elliptic corners.
fn inside(a: &Area, r: &[[f64; 2]; 4], x: f64, y: f64) -> bool {
    let (x0, y0, x1, y1) = (f64::from(a.x), f64::from(a.y), f64::from(a.x + a.w), f64::from(a.y + a.h));
    if x < x0 || x >= x1 || y < y0 || y >= y1 {
        return false;
    }
    (0..4).all(|i| {
        let [rx, ry] = r[i];
        let dx = if i == 0 || i == 3 { x0 + rx - x } else { x - (x1 - rx) };
        let dy = if i < 2 { y0 + ry - y } else { y - (y1 - ry) };
        rx == 0.0 || ry == 0.0 || dx <= 0.0 || dy <= 0.0 || (dx / rx).powi(2) + (dy / ry).powi(2) <= 1.0
    })
}
/// How much of a pixel is in the shape, by 16 x 16 points.
fn counted(m: &Matrix, x: usize, y: usize, inside: impl Fn(f64, f64) -> bool) -> f64 {
    let back = m.inverse().expect("a matrix that can be undone");
    const N: usize = 16;
    let hits = (0..N * N).filter(|i| {
        let at = |i: usize| (i as f64 + 0.5) / N as f64;
        let [u, v] = back.apply(x as f64 + at(i % N), y as f64 + at(i / N));
        inside(u, v)
    }).count();
    hits as f64 / (N * N) as f64
}
fn radii(c: &Corners) -> [[f64; 2]; 4] {
    c.0.map(|r| r.map(f64::from))
}

fn coverage() -> CaseResult {
    let ink = Rgba::new(250, 120, 10, 200);
    let shapes = [
        ("level, on halves", Area::new(5.5, 6.25, 70.25, 50.5), Corners::SQUARE, Matrix::IDENTITY, 1.5),
        ("round", Area::new(4.0, 4.0, 80.0, 60.0), Corners::round(14.0), Matrix::IDENTITY, 8.0),
        ("a circle", Area::new(20.3, 10.7, 50.0, 50.0), Corners::round(25.0), Matrix::IDENTITY, 8.0),
        ("four corners", Area::new(4.5, 4.0, 80.0, 60.0), Corners([[30.0, 10.0], [5.0, 25.0], [0.0, 0.0], [40.0, 30.0]]), Matrix::IDENTITY, 9.0),
        ("a small one", Area::new(40.2, 30.1, 3.0, 2.5), Corners::round(1.0), Matrix::IDENTITY, 8.0),
        ("turned", Area::new(-30.0, -20.0, 60.0, 40.0), Corners::round(9.0), Matrix::translate(48.0, 36.0).with(&Matrix::rotate(0.07)), 10.0),
        ("turned and stretched", Area::new(-10.0, -10.0, 20.0, 20.0), Corners::round(4.0), Matrix::translate(48.0, 36.0).with(&Matrix::scale(3.5, 2.5)).with(&Matrix::rotate(0.125)), 14.0),
    ];
    for (what, area, corners, matrix, by) in shapes {
        let mut s = painted(W, H, false, paper)?;
        s.push_matrix(&matrix);
        paint::fill(&mut s, area, corners, ink, Style::PLAIN);
        s.pop_matrix();
        let r = radii(&corners);
        near(what, &s, by, |x, y| over(premultiplied(ink), counted(&matrix, x, y, |u, v| inside(&area, &r, u, v)), px(paper(x, y))))?;
    }
    // A large opaque one, whose middle is drawn by itself, at four scales.
    for scale in [0.25f64, 0.7, 1.0, 3.0] {
        let (w, h) = (300usize, 220usize);
        let ink = Rgba::new(20, 90, 200, 255);
        let matrix = Matrix::translate(10.3, 7.8).with(&Matrix::scale(scale, scale));
        let size = |v: f64| (v / scale) as f32;
        let (area, corners) = (Area::new(0.0, 0.0, size(270.0), size(200.0)), Corners([[size(20.0); 2], [size(60.0), size(30.0)], [0.0; 2], [size(9.0); 2]]));
        let hole = (Area::new(size(40.0), size(40.0), size(190.0), size(100.0)), Corners::round(size(12.0)));
        for ring in [false, true] {
            let mut s = painted(w, h, false, paper)?;
            s.push_matrix(&matrix);
            if ring { paint::ring(&mut s, (area, corners), hole, ink.into(), Style::PLAIN) } else { paint::fill(&mut s, area, corners, ink, Style::PLAIN) }
            let (r, q) = (radii(&corners), radii(&hole.1));
            near(&format!("a large one by {scale}"), &s, 10.0, |x, y| {
                let k = counted(&matrix, x, y, |u, v| inside(&area, &r, u, v) && !(ring && inside(&hole.0, &q, u, v)));
                over(premultiplied(ink), k, px(paper(x, y)))
            })?;
        }
    }
    // A border: one box without another.
    let (outer, inner) = (Area::new(6.0, 6.0, 80.0, 58.0), Area::new(14.0, 10.0, 60.0, 50.0));
    let (a, b) = (Corners::round(16.0), Corners::round(8.0));
    let mut s = painted(W, H, false, paper)?;
    paint::ring(&mut s, (outer, a), (inner, b), ink.into(), Style::PLAIN);
    near("a border", &s, 8.0, |x, y| {
        let k = counted(&Matrix::IDENTITY, x, y, |u, v| inside(&outer, &radii(&a), u, v) && !inside(&inner, &radii(&b), u, v));
        over(premultiplied(ink), k, px(paper(x, y)))
    })?;
    // A box whose radii are too long has them fitted: 100 and 100 over 80 by 60 is 30.
    let mut long = painted(W, H, false, paper)?;
    paint::fill(&mut long, Area::new(4.0, 4.0, 80.0, 60.0), Corners::round(100.0), ink, Style::PLAIN);
    let mut fitted = painted(W, H, false, paper)?;
    paint::fill(&mut fitted, Area::new(4.0, 4.0, 80.0, 60.0), Corners::round(30.0), ink, Style::PLAIN);
    ensure(read(&long)? == read(&fitted)?, "26", "radii that are too long are not made smaller together")
}

const STOPS: [Stop; 4] = [
    Stop { at: 0.0, color: Rgba::new(255, 0, 0, 255) },
    Stop { at: 0.3, color: Rgba::new(0, 200, 40, 128) },
    Stop { at: 0.3, color: Rgba::new(20, 20, 255, 255) },
    Stop { at: 1.0, color: Rgba::new(255, 240, 0, 60) },
];
/// The color of a gradient at `t`.
fn stopped(stops: &[Stop], repeat: bool, t: f64) -> Px {
    let (first, last) = (f64::from(stops[0].at), f64::from(stops[stops.len() - 1].at));
    let t = if repeat { first + (t - first).rem_euclid(last - first) } else { t };
    let next = stops.iter().position(|s| f64::from(s.at) > t);
    match next {
        None => premultiplied(stops[stops.len() - 1].color),
        Some(0) => premultiplied(stops[0].color),
        Some(i) => {
            let (a, b) = (&stops[i - 1], &stops[i]);
            let w = (t - f64::from(a.at)) / f64::from(b.at - a.at);
            let (p, q) = (premultiplied(a.color), premultiplied(b.color));
            [0, 1, 2, 3].map(|c| p[c] + (q[c] - p[c]) * w)
        }
    }
}
/// Compare a gradient, but for the pixels where its color jumps, which one place may put on either side.
fn graded(what: &str, s: &Surface, stops: &[Stop], repeat: bool, t: impl Fn(f64, f64) -> f64) -> CaseResult {
    let w = s.width();
    let all = read(s)?;
    let mut worst = (0.0f64, String::new());
    for (i, got) in all.iter().enumerate() {
        let (x, y) = (i % w, i / w);
        let t = t(x as f64 + 0.5, y as f64 + 0.5);
        let off = [-1e-5, 0.0, 1e-5].map(|e| {
            let want = over(stopped(stops, repeat, t + e), 1.0, px(paper(x, y)));
            (0..4).map(|c| (f64::from(got[c]) - want[c]).abs()).fold(0.0, f64::max)
        }).into_iter().fold(f64::INFINITY, f64::min);
        if off > worst.0 { worst = (off, format!("{what}: pixel ({x},{y}) at {t:.5} is {got:?}")); }
    }
    println!("{what}: off by {:.2} at most", worst.0);
    // Four numbers are rounded, each by half a step at most: a stop's color, the mix, its alpha, and the paper's share.
    ensure(worst.0 <= 2.0, "26", worst.1)
}

fn linear() -> CaseResult {
    let whole = Area::new(0.0, 0.0, W as f32, H as f32);
    for turn in 0..16 {
        let angle = f64::from(turn) / 16.0 * std::f64::consts::TAU + 0.1;
        let (dx, dy) = (30.0 * angle.cos(), 30.0 * angle.sin());
        let (from, to) = ([48.0 - dx, 36.0 - dy], [48.0 + dx, 36.0 + dy]);
        let repeat = turn % 2 == 1;
        let mut s = painted(W, H, false, paper)?;
        let fill = Fill::Linear { from: from.map(|v| v as f32), to: to.map(|v| v as f32), stops: &STOPS, repeat };
        paint::fill_with(&mut s, whole, Corners::SQUARE, fill, Style::PLAIN);
        graded(&format!("linear {turn}"), &s, &STOPS, repeat, |x, y| ((x - from[0]) * dx * 2.0 + (y - from[1]) * dy * 2.0) / (4.0 * (dx * dx + dy * dy)))?;
    }
    // 64 stops, and a repeating one whose stops do not begin at 0.
    let many: Vec<Stop> = (0..64).map(|i| Stop { at: i as f32 / 63.0, color: Rgba::new((i * 4) as u8, 255 - (i * 3) as u8, (i * 37 % 256) as u8, 255) }).collect();
    let late = [Stop { at: 0.25, color: STOPS[0].color }, Stop { at: 0.5, color: STOPS[2].color }];
    for (what, stops, repeat) in [("64 stops", &many[..], false), ("from a quarter on", &late[..], true)] {
        let mut s = painted(W, H, false, paper)?;
        paint::fill_with(&mut s, whole, Corners::SQUARE, Fill::Linear { from: [3.0, 0.0], to: [90.0, 0.0], stops, repeat }, Style::PLAIN);
        graded(what, &s, stops, repeat, |x, _| (x - 3.0) / 87.0)?;
    }
    Ok(())
}

fn radial_conic() -> CaseResult {
    let whole = Area::new(0.0, 0.0, W as f32, H as f32);
    let late = [Stop { at: 0.2, color: STOPS[0].color }, Stop { at: 0.45, color: STOPS[1].color }, Stop { at: 0.6, color: STOPS[2].color }];
    for (what, stops, repeat) in [("radial", &STOPS[..], false), ("radial, repeating", &STOPS[..], true), ("radial, repeating from 0.2", &late[..], true)] {
        let mut s = painted(W, H, false, paper)?;
        paint::fill_with(&mut s, whole, Corners::SQUARE, Fill::Radial { center: [40.0, 30.0], radii: [50.0, 25.0], stops, repeat }, Style::PLAIN);
        graded(what, &s, stops, repeat, |x, y| ((x - 40.0) / 50.0).hypot((y - 30.0) / 25.0))?;
    }
    for (start, stops, repeat) in [(0.0, &STOPS[..], false), (0.15, &STOPS[..], false), (0.6, &late[..], true)] {
        let mut s = painted(W, H, false, paper)?;
        paint::fill_with(&mut s, whole, Corners::SQUARE, Fill::Conic { center: [40.2, 30.3], start, stops, repeat }, Style::PLAIN);
        graded(&format!("conic from {start}"), &s, stops, repeat, |x, y| {
            let t = ((x - 40.2).atan2(-(y - 30.3)) / std::f64::consts::TAU - f64::from(start)).rem_euclid(1.0);
            if t > 1.0 - 1e-6 { 0.0 } else { t }
        })?;
    }
    Ok(())
}

fn pictures() -> CaseResult {
    let fail = |e| CaseError(format!("a picture: {e:?}"));
    let rgba = |x: usize, y: usize| [(x * 9 + y) as u8, (y * 11) as u8, ((x ^ y) * 5) as u8, (x * 13 + y * 7) as u8];
    let (w, h) = (23, 17);
    let multiplied = |p: [u8; 4]| [p[2], p[1], p[0], 255].map(|v| (f64::from(v) * f64::from(p[3]) / 255.0).round());
    for layout in [Layout::BgraStraight, Layout::RgbaStraight, Layout::Bgrx, Layout::Rgbx, Layout::Bgr, Layout::Rgb] {
        let blue_first = matches!(layout, Layout::BgraStraight | Layout::Bgrx | Layout::Bgr);
        let stride = w * layout.bytes() + 5;
        let mut bytes = vec![0xee; stride * h];
        for (x, y) in (0..h).flat_map(|y| (0..w).map(move |x| (x, y))) {
            let p = rgba(x, y);
            let p = if blue_first { [p[2], p[1], p[0], p[3]] } else { p };
            bytes[y * stride + x * layout.bytes()..][..layout.bytes()].copy_from_slice(&p[..layout.bytes()]);
        }
        let t = Texture::from_pixels(w, h, &bytes, stride, layout).map_err(fail)?;
        let mut s = surface(w, h, Format::BGRA_PREMULTIPLIED)?;
        s.clear(Color::rgb(0, 0, 0));
        blit::blit(&mut s, &t, 0, 0);
        let opaque = !matches!(layout, Layout::BgraStraight | Layout::RgbaStraight);
        near(&format!("{layout:?}"), &s, 0.0, |x, y| {
            let p = rgba(x, y);
            if opaque { [p[2], p[1], p[0], 255].map(f64::from) } else { multiplied(p) }
        })?;
    }
    // A part replaced between two draws of one batch: the first has the old pixels, and the second the new ones.
    let old: Vec<u8> = (0..w * h).flat_map(|_| [10, 20, 30, 255]).collect();
    let t = Texture::from_pixels(w, h, &old, 4 * w, Layout::Bgra).map_err(fail)?;
    let mut s = surface(2 * w, h, Format::BGRX)?;
    let new: Vec<u8> = (0..5 * 4).flat_map(|_| [200, 100, 50, 255]).collect();
    s.batch(|s| {
        blit::blit(s, &t, 0, 0);
        let replaced = t.replace(Box { x: 3, y: 6, w: 5, h: 4 }, &new, 20, Layout::Bgra);
        blit::blit(s, &t, w as i32, 0);
        replaced
    }).map_err(fail)?;
    near("a part replaced", &s, 0.0, |x, y| {
        if x >= w + 3 && x < w + 8 && (6..10).contains(&y) { [200.0, 100.0, 50.0, 255.0] } else { [10.0, 20.0, 30.0, 255.0] }
    })?;
    ensure(t.replace(Box { x: 20, y: 0, w: 4, h: 1 }, &new, 20, Layout::Bgra).is_err(), "26", "a part outside the picture was taken")?;

    // A picture with alpha, drawn in every size, by the mean or the mix of its pixels.
    let (w, h) = (64usize, 48usize);
    let soft = |x: f64, y: f64| -> Px {
        let a = 130.0 + 120.0 * (x / 9.0).sin();
        [a * (0.5 + 0.4 * (y / 7.0).cos()), a * 0.3, a * (0.5 + 0.5 * (x / 11.0).cos()), a]
    };
    let bytes: Vec<u8> = (0..w * h).flat_map(|i| soft((i % w) as f64, (i / w) as f64).map(|v| v.round() as u8)).collect();
    let t = Texture::from_pixels(w, h, &bytes, 4 * w, Layout::Bgra).map_err(fail)?;
    let texel = |x: i64, y: i64| {
        let i = y.clamp(0, h as i64 - 1) as usize * w + x.clamp(0, w as i64 - 1) as usize;
        [0, 1, 2, 3].map(|c| f64::from(bytes[4 * i + c]))
    };
    let mixed = |u: f64, v: f64| {
        let (u, v) = (u - 0.5, v - 0.5);
        let (x, y) = (u.floor(), v.floor());
        let (fx, fy) = (u - x, v - y);
        let (x, y) = (x as i64, y as i64);
        [0, 1, 2, 3].map(|c| {
            (texel(x, y)[c] * (1.0 - fx) + texel(x + 1, y)[c] * fx) * (1.0 - fy) + (texel(x, y + 1)[c] * (1.0 - fx) + texel(x + 1, y + 1)[c] * fx) * fy
        })
    };
    for (tw, th, by) in [(64usize, 48usize, 1.0), (200, 150, 2.0), (91, 48, 2.0), (32, 24, 2.5), (16, 12, 2.0), (9, 7, 2.0), (3, 2, 4.0)] {
        let mut s = painted(tw, th, false, paper)?;
        paint::picture(&mut s, &t, Area::new(0.0, 0.0, tw as f32, th as f32), Style::PLAIN);
        let (sx, sy) = (w as f64 / tw as f64, h as f64 / th as f64);
        near(&format!("a picture over {tw} x {th}"), &s, by, |x, y| {
            // The mean of 16 x 16 samples where it shrinks.
            let n = if sx > 1.0 || sy > 1.0 { 16 } else { 1 };
            let mut sum = [0.0; 4];
            for (i, j) in (0..n).flat_map(|j| (0..n).map(move |i| (i, j))) {
                let at = |v: usize, i: usize, by: f64| (v as f64 + (i as f64 + 0.5) / f64::from(n as u32)) * by;
                let p = mixed(at(x, i, sx), at(y, j, sy));
                for c in 0..4 { sum[c] += p[c] / f64::from((n * n) as u32); }
            }
            over(sum, 1.0, px(paper(x, y)))
        })?;
    }
    // One that is 100 times smaller is shrunk in two steps.
    let large = 1600usize;
    let board: Vec<u8> = (0..large * large).flat_map(|i| if (i % large / 50 + i / large / 50) % 2 == 0 { [255; 4] } else { [0, 0, 0, 255] }).collect();
    let t = Texture::from_pixels(large, large, &board, 4 * large, Layout::Bgra).map_err(fail)?;
    let mut s = surface(16, 16, Format::BGRX)?;
    paint::picture(&mut s, &t, Area::new(0.0, 0.0, 16.0, 16.0), Style::PLAIN);
    near("a board, 100 times smaller", &s, 1.0, |_, _| [127.5, 127.5, 127.5, 255.0])
}

fn clips() -> CaseResult {
    let (area, corners) = (Area::new(12.0, 9.0, 66.0, 50.0), Corners::round(18.0));
    let turned = Matrix::translate(48.0, 36.0).with(&Matrix::rotate(-0.06)).with(&Matrix::translate(-48.0, -36.0));
    let mut font = raster_font()?;
    let picture = painted(W, H, true, |x, y| [(x * 2) as u8 / 2, y as u8, 40, 128])?;
    let fixed = Color::rgb(240, 200, 20);
    type Draw<'a> = (&'static str, std::boxed::Box<dyn FnMut(&mut Surface) + 'a>);
    let mut draws: Vec<Draw> = vec![
        ("a clear", std::boxed::Box::new(|s| s.clear(fixed))),
        ("rectangles", std::boxed::Box::new(|s| libgfx::shapes::fill_rect(s, 5, 5, 80, 60, fixed))),
        ("a gradient", std::boxed::Box::new(|s| libgfx::shapes::gradient_v(s, 0, 0, W as i32, H as i32, fixed, INK))),
        ("a circle", std::boxed::Box::new(|s| libgfx::shapes::fill_circle(s, 48, 36, 34, fixed))),
        ("a copy", std::boxed::Box::new(|s| blit::blit(s, &picture, 0, 0))),
        ("a blend", std::boxed::Box::new(|s| blit::blit_over(s, &picture, 3, 2))),
        ("text", std::boxed::Box::new(|s| { libgfx::ttf_font::draw_text(s, &mut font, "Wagen Wagen", 2, 40, 30.0, fixed); })),
        ("a paint", std::boxed::Box::new(|s| paint::fill(s, Area::new(0.0, 0.0, 90.0, 70.0), Corners::round(5.0), INK, Style::opacity(150)))),
    ];
    for (what, draw) in &mut draws {
        // Without a clip, and under two of them.
        let mut free = painted(W, H, false, paper)?;
        draw(&mut free);
        let free = read(&free)?;
        for batched in [false, true] {
            let mut s = painted(W, H, false, paper)?;
            let clipped = |s: &mut Surface, draw: &mut dyn FnMut(&mut Surface)| {
                s.push_matrix(&turned);
                s.push_round_clip(area, corners);
                s.pop_matrix();
                s.push_round_clip(Area::new(0.0, 20.5, 96.0, 30.0), Corners::SQUARE);
                draw(s);
                s.pop_clip();
                s.pop_clip();
            };
            if batched { s.batch(|s| clipped(s, draw)) } else { clipped(&mut s, draw) }
            // After them the clip is as it was.
            libgfx::shapes::fill_rect(&mut s, 0, 0, 2, 2, fixed);
            near(&format!("{what} under clips"), &s, 10.0, |x, y| {
                if x < 2 && y < 2 { return [20.0, 200.0, 240.0, 255.0]; }
                let k = counted(&turned, x, y, |u, v| inside(&area, &radii(&corners), u, v));
                let k = k * (y as f64 + 1.0 - 20.5).clamp(0.0, 1.0) * (50.5 - y as f64).clamp(0.0, 1.0);
                let (new, old) = (px(free[y * W + x]), px(paper(x, y)));
                [0, 1, 2, 3].map(|c| new[c] * k + old[c] * (1.0 - k))
            })?;
        }
    }
    Ok(())
}
fn raster_font() -> Result<libgfx::ttf_font::CachedFont, CaseError> {
    let bytes = std::fs::read(repository!("fonts/DejaVuSans.ttf")).map_err(|e| CaseError(e.to_string()))?;
    Ok(libgfx::ttf_font::CachedFont::new(libgfx::ttf_font::Font::parse(&bytes).map_err(|e| CaseError(format!("{e:?}")))?, 256))
}

fn groups() -> CaseResult {
    let (red, blue) = (Color::rgb(220, 30, 30), Color::rgb(20, 60, 230));
    let (a, b) = ([10i32, 10, 40, 40], [30i32, 20, 50, 40]);
    let has = |r: [i32; 4], x: usize, y: usize| in_rect(x as i64, y as i64, r[0].into(), r[1].into(), r[2].into(), r[3].into());
    for (batched, opacity) in [(false, 128u8), (true, 40), (false, 255)] {
        let mut s = painted(W, H, false, paper)?;
        let draw = |s: &mut Surface| s.group(Box { x: 0, y: 0, w: W as i32, h: 52 }, Style { opacity, blend: blend::NORMAL }, &[], |s| {
            libgfx::shapes::fill_rect(s, a[0], a[1], a[2], a[3], red);
            libgfx::shapes::fill_rect(s, b[0], b[1], b[2], b[3], blue);
            // A group in the group, where blue is only half there.
            s.group(Box { x: 60, y: 40, w: 30, h: 30 }, Style::opacity(128), &[], |s| libgfx::shapes::fill_rect(s, 60, 40, 30, 30, red));
        });
        if batched { s.batch(draw) } else { draw(&mut s) }
        let k = f64::from(opacity) / 255.0;
        near(&format!("a group of {opacity}"), &s, 1.6, |x, y| {
            let old = px(paper(x, y));
            if y >= 52 { return old; }
            let mut top = [0.0; 4];
            if has(a, x, y) { top = [30.0, 30.0, 220.0, 255.0]; }
            if has(b, x, y) { top = [230.0, 60.0, 20.0, 255.0]; }
            if has([60, 40, 30, 30], x, y) { top = over([30.0, 30.0, 220.0, 255.0], 128.0 / 255.0, top); }
            over(top, k, old)
        })?;
    }
    Ok(())
}

/// W3C's Compositing and Blending, sections 10.1 and 10.2, over straight colors of 0 to 1.
fn blended(mode: u32, b: [f64; 3], s: [f64; 3]) -> [f64; 3] {
    let lum = |c: [f64; 3]| 0.11 * c[0] + 0.59 * c[1] + 0.3 * c[2];
    let sat = |c: [f64; 3]| c.iter().fold(0.0f64, |a, &v| a.max(v)) - c.iter().fold(1.0f64, |a, &v| a.min(v));
    let set_lum = |c: [f64; 3], l: f64| {
        let d = l - lum(c);
        let mut c = c.map(|v| v + d);
        let (l, n, x) = (lum(c), c.iter().fold(f64::MAX, |a, &v| a.min(v)), c.iter().fold(f64::MIN, |a, &v| a.max(v)));
        if n < 0.0 { c = c.map(|v| l + (v - l) * l / (l - n)); }
        if x > 1.0 { c = c.map(|v| l + (v - l) * (1.0 - l) / (x - l)); }
        c
    };
    let set_sat = |c: [f64; 3], s: f64| {
        let (n, r) = (c.iter().fold(f64::MAX, |a, &v| a.min(v)), sat(c));
        c.map(|v| if r > 0.0 { (v - n) * s / r } else { 0.0 })
    };
    match mode {
        blend::HUE => return set_lum(set_sat(s, sat(b)), lum(b)),
        blend::SATURATION => return set_lum(set_sat(b, sat(s)), lum(b)),
        blend::COLOR => return set_lum(s, lum(b)),
        blend::LUMINOSITY => return set_lum(b, lum(s)),
        _ => {}
    }
    [0, 1, 2].map(|i| {
        let (cb, cs) = (b[i], s[i]);
        let multiply = |a: f64, b: f64| a * b;
        let screen = |a: f64, b: f64| a + b - a * b;
        let hard = |cb: f64, cs: f64| if cs <= 0.5 { multiply(cb, 2.0 * cs) } else { screen(cb, 2.0 * cs - 1.0) };
        match mode {
            blend::MULTIPLY => multiply(cb, cs),
            blend::SCREEN => screen(cb, cs),
            blend::OVERLAY => hard(cs, cb),
            blend::DARKEN => cb.min(cs),
            blend::LIGHTEN => cb.max(cs),
            blend::COLOR_DODGE => if cb == 0.0 { 0.0 } else if cs == 1.0 { 1.0 } else { (cb / (1.0 - cs)).min(1.0) },
            blend::COLOR_BURN => if cb == 1.0 { 1.0 } else if cs == 0.0 { 0.0 } else { 1.0 - ((1.0 - cb) / cs).min(1.0) },
            blend::HARD_LIGHT => hard(cb, cs),
            blend::SOFT_LIGHT => if cs <= 0.5 { cb - (1.0 - 2.0 * cs) * cb * (1.0 - cb) } else {
                let d = if cb <= 0.25 { ((16.0 * cb - 12.0) * cb + 4.0) * cb } else { cb.sqrt() };
                cb + (2.0 * cs - 1.0) * (d - cb)
            },
            blend::DIFFERENCE => (cb - cs).abs(),
            blend::EXCLUSION => cb + cs - 2.0 * cb * cs,
            _ => cs,
        }
    })
}
fn blends() -> CaseResult {
    for mode in 0..blend::COUNT {
        for (alpha, source) in [(255u8, 255u8), (200, 120)] {
            let back = |x: usize, y: usize| {
                let m = |v: usize| (v * usize::from(alpha) / 255) as u8;
                [m(x * 255 / (W - 1)), m(y * 255 / (H - 1)), m((x * 5 + y * 3) % 256), alpha]
            };
            let mut s = painted(W, H, true, back)?;
            let c = Rgba::new(210, 90, 40, source);
            paint::fill(&mut s, Area::new(0.0, 0.0, W as f32, H as f32), Corners::SQUARE, c, Style::blend(mode));
            // Small colors of little alpha are coarse: one step of the backdrop is a step of its straight color.
            near(&format!("mode {mode} of {source} on {alpha}"), &s, 2.6, |x, y| {
                let b = px(back(x, y));
                let sa = f64::from(source) / 255.0;
                let ba = b[3] / 255.0;
                let cs = [40.0, 90.0, 210.0].map(|v| v / 255.0);
                let cb = [0, 1, 2].map(|i| (b[i] / b[3]).min(1.0));
                let p = premultiplied(c);
                match mode {
                    blend::PLUS => return [0, 1, 2, 3].map(|i| (b[i] + p[i]).min(255.0)),
                    blend::KEEP => return b.map(|v| v * sa),
                    blend::CUT => return b.map(|v| v * (1.0 - sa)),
                    _ => {}
                }
                let m = blended(mode, cb, cs);
                let out = |i: usize| 255.0 * (sa * (1.0 - ba) * cs[i] + sa * ba * m[i] + (1.0 - sa) * ba * cb[i]);
                [out(0), out(1), out(2), 255.0 * (sa + ba - sa * ba)]
            })?;
        }
    }
    Ok(())
}

/// The sum of a Gaussian over `at`, both ways one after the other. Outside the picture it is transparent.
fn convolved(w: usize, h: usize, sigma: f64, at: &dyn Fn(usize, usize) -> Px) -> Vec<Px> {
    let reach = (4.5 * sigma).ceil() as i64;
    let weights: Vec<f64> = (-reach..=reach).map(|i| (-(i * i) as f64 / (2.0 * sigma * sigma)).exp()).collect();
    let all: f64 = weights.iter().sum();
    let pass = |from: &[Px], dx: i64, dy: i64| -> Vec<Px> {
        (0..w * h).map(|i| {
            let (x, y) = ((i % w) as i64, (i / w) as i64);
            let mut sum = [0.0; 4];
            for (n, k) in (-reach..=reach).zip(&weights) {
                let (u, v) = (x + n * dx, y + n * dy);
                if u >= 0 && v >= 0 && u < w as i64 && v < h as i64 {
                    let p = from[v as usize * w + u as usize];
                    for c in 0..4 { sum[c] += p[c] * k / all; }
                }
            }
            sum
        }).collect()
    };
    let first: Vec<Px> = (0..w * h).map(|i| at(i % w, i / w)).collect();
    pass(&pass(&first, 1, 0), 0, 1)
}
fn blurs() -> CaseResult {
    let (w, h) = (320usize, 240usize);
    let shape = |x: usize, y: usize| (110..210).contains(&x) && (80..160).contains(&y);
    let mut costs = Vec::new();
    for sigma in [0.6f64, 1.0, 2.5, 4.0, 7.0, 13.0, 24.0] {
        let mut s = painted(w, h, false, |_, _| [255; 4])?;
        let before = breengel_system::gpu::counters();
        s.group(Box { x: 0, y: 0, w: w as i32, h: h as i32 }, Style::PLAIN, &[Filter::Blur(sigma as f32)], |s| {
            libgfx::shapes::fill_rect(s, 110, 80, 100, 80, Color::rgb(0, 0, 0));
        });
        let want = convolved(w, h, sigma, &|x, y| if shape(x, y) { [0.0, 0.0, 0.0, 255.0] } else { [0.0; 4] });
        near(&format!("a blur of {sigma}"), &s, 3.0, |x, y| over(want[y * w + x], 1.0, [255.0; 4]))?;
        let after = breengel_system::gpu::counters();
        costs.push(after.submissions - before.submissions);
    }
    println!("submissions by sigma: {costs:?}");
    // Glass: what is behind a round box is blurred, and nothing else is.
    let stripes = |x: usize, y: usize| if (x / 8 + y / 8) % 2 == 0 { [250, 240, 30, 255] } else { [20, 30, 200, 255] };
    let mut s = painted(w, h, false, stripes)?;
    let (area, corners) = (Area::new(80.0, 60.0, 160.0, 120.0), Corners::round(24.0));
    s.blur_behind(area, corners, 5.0);
    let want = convolved(w, h, 5.0, &|x, y| px(stripes(x, y)));
    near("glass", &s, 7.0, |x, y| {
        let k = counted(&Matrix::IDENTITY, x, y, |u, v| inside(&area, &radii(&corners), u, v));
        let (new, old) = (want[y * w + x], px(stripes(x, y)));
        [0, 1, 2, 3].map(|c| new[c] * k + old[c] * (1.0 - k))
    })
}

fn shadows() -> CaseResult {
    let (w, h) = (240usize, 180usize);
    let ink = Rgba::new(0, 0, 0, 255);
    for (area, radius, sigma) in [
        (Area::new(60.0, 50.0, 120.0, 80.0), 0.0f32, 6.0f64), (Area::new(60.0, 50.0, 120.0, 80.0), 20.0, 6.0),
        (Area::new(60.0, 50.0, 120.0, 80.0), 40.0, 10.0), (Area::new(80.0, 60.0, 50.0, 50.0), 25.0, 12.0),
        (Area::new(80.0, 60.0, 90.0, 20.0), 10.0, 2.0),
    ] {
        let corners = Corners::round(radius);
        let shape = |x: usize, y: usize| [0.0, 0.0, 0.0, 255.0 * counted(&Matrix::IDENTITY, x, y, |u, v| inside(&area, &radii(&corners), u, v))];
        let want = convolved(w, h, sigma, &shape);
        let what = format!("of {} x {}, {radius} round, by {sigma}", area.w, area.h);
        let mut s = painted(w, h, false, |_, _| [255; 4])?;
        paint::shadow(&mut s, area, corners, sigma as f32, ink, None);
        near(&format!("a shadow {what}"), &s, 2.0, |x, y| over(want[y * w + x], 1.0, [255.0; 4]))?;
        // Left out where the box itself is, and then only its inside.
        let mut s = painted(w, h, false, |_, _| [255; 4])?;
        paint::shadow(&mut s, area, corners, sigma as f32, ink, Some((area, corners)));
        near(&format!("outside {what}"), &s, 7.0, |x, y| over(want[y * w + x], 1.0 - shape(x, y)[3] / 255.0, [255.0; 4]))?;
        let mut s = painted(w, h, false, |_, _| [255; 4])?;
        paint::inner_shadow(&mut s, area, corners, (area, corners), sigma as f32, ink);
        near(&format!("inside {what}"), &s, 8.0, |x, y| over([0.0, 0.0, 0.0, 255.0 - want[y * w + x][3]], shape(x, y)[3] / 255.0, [255.0; 4]))?;
    }
    Ok(())
}

fn text_in_groups() -> CaseResult {
    let mut font = raster_font()?;
    let ink = Color::rgb(250, 30, 60);
    let mut plain = painted(W, H, false, paper)?;
    libgfx::ttf_font::draw_text(&mut plain, &mut font, "Group", 4, 20, 26.0, ink);
    let plain = read(&plain)?;
    let mut s = painted(W, H, false, paper)?;
    // A mode that changes nothing in the picture, but makes it a group.
    s.group(Box { x: 0, y: 0, w: W as i32, h: H as i32 }, Style::opacity(254), &[], |s| {
        libgfx::ttf_font::draw_text(s, &mut font, "Group", 4, 20, 26.0, ink);
    });
    near("text in a group", &s, 2.6, |x, y| px(plain[y * W + x]))?;
    ensure((0..W * H).any(|i| plain[i] != paper(i % W, i / W)), "26", "no text was drawn")?;
    // Its shadow.
    let mut s = painted(W, H, false, |_, _| [255; 4])?;
    s.group(Box { x: 0, y: 0, w: W as i32, h: H as i32 }, Style::PLAIN, &[Filter::Shadow { x: 3.0, y: 2.0, sigma: 1.5, color: Rgba::new(0, 0, 200, 255) }], |s| {
        libgfx::ttf_font::draw_text(s, &mut font, "Group", 4, 20, 26.0, ink);
    });
    let all = read(&s)?;
    ensure(all.iter().any(|p| p[0] > 200 && p[1] < 180 && p[2] < 180), "26", "the text has no shadow")?;
    ensure(all.iter().any(|p| [60, 30, 250].iter().zip(p).all(|(&a, &b)| i32::abs(a - i32::from(b)) < 3)), "26", "the shadow has no text")
}

/// Every paint over the largest screen: none is cut into bands, and none of them is refused.
fn whole_screen() -> CaseResult {
    let (w, h) = (5120usize, 2880usize);
    let mut s = surface(w, h, Format::BGRX)?;
    let whole = Area::new(0.0, 0.0, w as f32, h as f32);
    let before = breengel_system::gpu::counters();
    s.batch(|s| {
        paint::fill_with(s, whole, Corners::SQUARE, Fill::Linear { from: [0.0, 0.0], to: [5120.0, 2880.0], stops: &STOPS, repeat: false }, Style::PLAIN);
        paint::fill_with(s, whole, Corners::round(300.0), Fill::Radial { center: [2560.0, 1440.0], radii: [2560.0, 1440.0], stops: &STOPS, repeat: false }, Style::opacity(99));
        paint::fill_with(s, whole, Corners::SQUARE, Fill::Conic { center: [2560.0, 1440.0], start: 0.0, stops: &STOPS, repeat: false }, Style::opacity(99));
        paint::shadow(s, Area::new(300.0, 300.0, 4520.0, 2280.0), Corners::round(40.0), 60.0, Rgba::new(0, 0, 0, 90), None);
    });
    s.wait().map_err(|e| CaseError(format!("drawing {}", outcome(e))))?;
    let drawn = breengel_system::gpu::counters().instances - before.instances;
    println!("{drawn} instances");
    ensure(s.error().is_none() && drawn <= 8, "26", format!("{drawn} instances, error {:?}", s.error()))
}

/// The lines of a path, each curve cut into 64, in pixels by `m`: `x' = m0 x + m1 y + m2` and so on.
fn cut(path: &Path, m: [f64; 6]) -> Vec<[f64; 4]> {
    let at = |p: [f32; 2]| {
        let (x, y) = (f64::from(p[0]), f64::from(p[1]));
        [m[0] * x + m[1] * y + m[2], m[3] * x + m[4] * y + m[5]]
    };
    let mut out = Vec::new();
    let (mut first, mut last) = ([0.0; 2], [0.0; 2]);
    for step in &path.steps {
        let points: Vec<[f64; 2]> = match *step {
            Step::Move(p) => { first = at(p); last = first; continue }
            Step::Line(p) => vec![at(p)],
            Step::Close => vec![first],
            Step::Quad(c, p) => (1..=64).map(|i| {
                let t = f64::from(i) / 64.0;
                let (c, p) = (at(c), at(p));
                [0, 1].map(|k| last[k] * (1.0 - t).powi(2) + 2.0 * c[k] * t * (1.0 - t) + p[k] * t * t)
            }).collect(),
            Step::Cubic(c, d, p) => (1..=64).map(|i| {
                let t = f64::from(i) / 64.0;
                let (c, d, p) = (at(c), at(d), at(p));
                [0, 1].map(|k| last[k] * (1.0 - t).powi(3) + 3.0 * c[k] * t * (1.0 - t).powi(2) + 3.0 * d[k] * t * t * (1.0 - t) + p[k] * t.powi(3))
            }).collect(),
        };
        for p in points {
            out.push([last[0], last[1], p[0], p[1]]);
            last = p;
        }
    }
    out
}
/// How much of each pixel of a `w` by `h` picture is inside `lines`: 32 rows of points, each exactly across.
fn filled(lines: &[[f64; 4]], w: usize, h: usize, even_odd: bool) -> Vec<f64> {
    const ROWS: usize = 32;
    let mut out = vec![0.0; w * h];
    for row in 0..h * ROWS {
        let y = (row as f64 + 0.5) / ROWS as f64;
        let mut at: Vec<(f64, i32)> = lines.iter().filter(|l| (l[1] <= y) != (l[3] <= y))
            .map(|l| (l[0] + (y - l[1]) / (l[3] - l[1]) * (l[2] - l[0]), if l[3] > l[1] { 1 } else { -1 })).collect();
        at.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut winding = 0;
        for pair in at.windows(2) {
            winding += pair[0].1;
            let inside = if even_odd { winding % 2 != 0 } else { winding != 0 };
            if !inside { continue; }
            let (a, b) = (pair[0].0.clamp(0.0, w as f64), pair[1].0.clamp(0.0, w as f64));
            for x in a as usize..(b.ceil() as usize).min(w) {
                out[row / ROWS * w + x] += ((x as f64 + 1.0).min(b) - (x as f64).max(a)).max(0.0) / ROWS as f64;
            }
        }
    }
    out
}

fn glyph_places() -> CaseResult {
    let bytes = std::fs::read(repository!("fonts/DejaVuSans.ttf")).map_err(|e| CaseError(e.to_string()))?;
    let font = libgfx::ttf_font::Font::parse(&bytes).map_err(|e| CaseError(format!("{e:?}")))?;
    let text: Vec<u32> = "Rag&e8S".chars().map(|c| font.glyph_index(c).into()).collect();
    let turned = Matrix::translate(10.0, 60.0).with(&Matrix::rotate(-0.09)).with(&Matrix::scale(1.2, 0.9));
    for (what, size, matrix, color, top) in [
        ("quarters", 15.0f32, Matrix::IDENTITY, Rgba::new(10, 200, 250, 255), 20.0f32),
        ("with alpha", 22.0, Matrix::translate(1.3, 4.0), Rgba::new(250, 20, 30, 130), 30.0),
        ("turned", 20.0, turned, Rgba::new(0, 0, 0, 255), 0.0),
        ("large", 420.0, Matrix::IDENTITY, Rgba::new(40, 90, 0, 255), 140.0),
        ("very large", 3000.0, Matrix::translate(-530.0, 600.0), Rgba::new(40, 90, 0, 200), 140.0),
    ] {
        let mut want = vec![0.0f64; W * H];
        let scale = f64::from(size) / f64::from(font.em());
        let mut places = Vec::new();
        for (i, &id) in text.iter().enumerate() {
            let g = Glyph { id, x: 2.0 + i as f32 * (size * 0.8 + 0.25), y: top };
            places.push(g);
            let [x, y] = matrix.apply(g.x.into(), g.y.into());
            // Where the contract puts it: to a quarter, and level text on a whole row.
            let quarter = |v: f64| (v * 4.0 + 0.5).floor() / 4.0;
            let (x, y) = (quarter(x), if matrix.is_level() { (y + 0.5).floor() } else { quarter(y) });
            let [a, b, c, d, _, _] = matrix.0;
            let mut path = Path::new();
            font.outline(id, &mut path).map_err(|e| CaseError(format!("{e:?}")))?;
            let one = filled(&cut(&path, [a * scale, -c * scale, x, b * scale, -d * scale, y]), W, H, false);
            // Each is drawn over the last.
            want.iter_mut().zip(one).for_each(|(w, k)| *w = 1.0 - (1.0 - *w) * (1.0 - k * f64::from(color.a) / 255.0));
        }
        ensure(want.iter().any(|&k| k > 0.5), "26", format!("{what}: nothing to see"))?;
        for turn in 0..2 {
            // The second time from what was kept.
            let mut s = painted(W, H, false, paper)?;
            s.push_matrix(&matrix);
            s.batch(|s| glyphs::draw_glyphs(s, &font, size, &places, color));
            s.pop_matrix();
            let ink = Rgba { a: 255, ..color };
            near(&format!("{what}, {turn}"), &s, 20.0, |x, y| over(premultiplied(ink), want[y * W + x], px(paper(x, y))))?;
        }
    }
    Ok(())
}

fn glyph_pages() -> CaseResult {
    let bytes = std::fs::read(repository!("fonts/DejaVuSans.ttf")).map_err(|e| CaseError(e.to_string()))?;
    let font = libgfx::ttf_font::Font::parse(&bytes).map_err(|e| CaseError(format!("{e:?}")))?;
    let draw = |from: u32, size: f32| -> Result<Vec<[u8; 4]>, CaseError> {
        let mut s = surface(900, 300, Format::BGRX)?;
        s.clear(WHITE);
        let all: Vec<Glyph> = (0..220).map(|i| Glyph { id: from + i, x: 4.0 + (i % 20) as f32 * 44.1, y: 30.0 + (i / 20) as f32 * 24.0 }).collect();
        s.batch(|s| glyphs::draw_glyphs(s, &font, size, &all, INK));
        read(&s)
    };
    let first = draw(40, 20.0)?;
    let mut most = (0, 0);
    // A zoom through 90 sizes, each with other glyphs.
    for step in 0..90 {
        draw(40 + step * 7, 40.0 + step as f32 / 3.0)?;
        let (count, bytes) = glyphs::kept();
        most = (most.0.max(count), most.1.max(bytes));
        ensure(bytes <= glyphs::PAGES * glyphs::PAGE * glyphs::PAGE * 4, "26", format!("{bytes} bytes of glyphs are kept"))?;
    }
    println!("at most {} glyphs in {} MiB", most.0, most.1 >> 20);
    ensure(most.1 == glyphs::PAGES * glyphs::PAGE * glyphs::PAGE * 4, "26", "the pages were never full, so none was emptied")?;
    ensure(draw(40, 20.0)? == first, "26", "a glyph that was let go of came back different")?;
    // One text that needs more glyphs than there is room for.
    let mut s = surface(3000, 3000, Format::BGRX)?;
    s.clear(WHITE);
    let many: Vec<Glyph> = (0..2400).map(|i| Glyph { id: 36 + i, x: 10.0 + (i % 40) as f32 * 74.0, y: 100.0 + (i / 40) as f32 * 48.0 }).collect();
    glyphs::forget();
    glyphs::draw_glyphs(&mut s, &font, 150.0, &many, INK);
    let whole = read(&s)?;
    let mut again = surface(3000, 3000, Format::BGRX)?;
    again.clear(WHITE);
    for part in many.chunks(100) { glyphs::draw_glyphs(&mut again, &font, 150.0, part, INK); }
    // The letters overlap, and which comes first depends on their pages: that may move a rounding.
    near("a text that needs every page", &again, 3.0, |x, y| px(whole[y * 3000 + x]))
}

fn paths() -> CaseResult {
    let star: Vec<[f32; 2]> = (0..5).map(|i| {
        let t = f64::from(i * 2) / 5.0 * std::f64::consts::TAU;
        [(48.0 + 33.0 * t.sin()) as f32, (37.0 - 33.0 * t.cos()) as f32]
    }).collect();
    let star = Path::polygon(&star);
    let mut heart = Path::new();
    heart.move_to(48.0, 64.0).cubic_to([0.0, 30.0], [30.0, -10.0], [48.0, 20.0]).cubic_to([66.0, -10.0], [96.0, 30.0], [48.0, 64.0]).close();
    // Large ones are rasterized only along their edges.
    let (w, h) = (700usize, 500usize);
    let mut random = Seeded(41);
    for (what, count, rule) in [("a large star", 5, Rule::EvenOdd), ("a large star, filled", 5, Rule::NonZero), ("40 corners", 40, Rule::EvenOdd), ("40 corners, filled", 40, Rule::NonZero)] {
        let points: Vec<[f32; 2]> = (0..count).map(|i| {
            let t = f64::from(i * 2) / 5.0 * std::f64::consts::TAU;
            if count == 5 { [(350.0 + 330.0 * t.sin()) as f32, (270.0 - 260.0 * t.cos()) as f32] } else { [random.range(-200, 900) as f32, random.range(-200, 700) as f32] }
        }).collect();
        let path = Path::polygon(&points);
        let want = filled(&cut(&path, [1.0, 0.0, 0.0, 0.0, 1.0, 0.0]), w, h, rule == Rule::EvenOdd);
        for ink in [Rgba::new(200, 30, 60, 150), Rgba::new(20, 30, 60, 255)] {
            let mut s = painted(w, h, false, paper)?;
            glyphs::fill_path(&mut s, &path, rule, ink.into(), Style::PLAIN).unwrap();
            near(what, &s, 18.0, |x, y| over(premultiplied(ink), want[y * w + x], px(paper(x, y))))?;
        }
    }
    // A gradient in the plain style leaves what is beside the path as it was.
    let mut s = painted(W, H, false, paper)?;
    let stops = [Stop { at: 0.0, color: Rgba::new(255, 200, 0, 255) }, Stop { at: 1.0, color: Rgba::new(0, 90, 255, 255) }];
    let box_ = Path::polygon(&[[10.0, 10.0], [50.0, 10.0], [50.0, 40.0], [10.0, 40.0]]);
    glyphs::fill_path(&mut s, &box_, Rule::NonZero, Fill::Linear { from: [0.0, 0.0], to: [96.0, 0.0], stops: &stops, repeat: false }, Style::PLAIN).unwrap();
    near("a box as a path, of a gradient", &s, 3.0, |x, y| if (10..50).contains(&x) && (10..40).contains(&y) { stopped(&stops, false, (x as f64 + 0.5) / 96.0) } else { px(paper(x, y)) })?;
    let half = Rgba::new(200, 30, 60, 150);
    for (what, path, rule) in [("a star", &star, Rule::NonZero), ("a hollow star", &star, Rule::EvenOdd), ("a heart", &heart, Rule::NonZero)] {
        let want = filled(&cut(path, [1.0, 0.0, 0.0, 0.0, 1.0, 0.0]), W, H, rule == Rule::EvenOdd);
        let mut s = painted(W, H, false, paper)?;
        glyphs::fill_path(&mut s, path, rule, half.into(), Style::PLAIN).unwrap();
        near(what, &s, 10.0, |x, y| over(premultiplied(half), want[y * W + x], px(paper(x, y))))?;
        // With a gradient, multiplied, in a round clip.
        let mut s = painted(W, H, false, paper)?;
        let stops = [Stop { at: 0.0, color: Rgba::new(255, 200, 0, 255) }, Stop { at: 1.0, color: Rgba::new(0, 90, 255, 255) }];
        let style = Style { opacity: 200, blend: blend::MULTIPLY };
        glyphs::fill_path(&mut s, path, rule, Fill::Linear { from: [0.0, 0.0], to: [96.0, 0.0], stops: &stops, repeat: false }, style).unwrap();
        near(&format!("{what} of a gradient"), &s, 10.0, |x, y| {
            let c = stopped(&stops, false, (x as f64 + 0.5) / 96.0);
            let (b, k) = (px(paper(x, y)), want[y * W + x] * 200.0 / 255.0);
            [0, 1, 2, 3].map(|i| if i == 3 { 255.0 } else { b[i] * (1.0 - k) + b[i] * c[i] / 255.0 * k })
        })?;
    }
    Ok(())
}

/// A font of glyphs with colors, one unit of which is a pixel at size 100.
struct Painted {
    id: u64,
    png: Vec<u8>,
}
impl Painted {
    fn corners(x0: f32, y0: f32, x1: f32, y1: f32) -> Path {
        Path::polygon(&[[x0, y0], [x1, y0], [x1, y1], [x0, y1]])
    }
    fn acts(glyph: u32) -> Vec<Act> {
        const SAME: [f32; 6] = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0];
        let whole = || Some(Self::corners(0.0, 0.0, 40.0, 40.0));
        let fill = |paint: Paint, matrix: [f32; 6]| Act::Fill { path: whole(), paint, matrix };
        let stops = || vec![Part { at: 0.0, color: [250, 10, 20, 255] }, Part { at: 1.0, color: [0, 120, 240, 255] }];
        match glyph {
            1 => vec![fill(Paint::Color([200, 30, 60, 255]), SAME), Act::Fill { path: Some(Self::corners(10.0, 10.0, 30.0, 20.0)), paint: Paint::Color([0, 200, 90, 128]), matrix: SAME }],
            2 => vec![fill(Paint::Color([200, 100, 60, 255]), SAME), Act::Begin, Act::Fill { path: None, paint: Paint::Color([0, 128, 255, 255]), matrix: SAME }, Act::Keep(Self::corners(20.0, 5.0, 40.0, 25.0)), Act::End(blend::MULTIPLY)],
            // The matrix is for the paint alone: twice as long, and from 10 on.
            3 => vec![fill(Paint::Linear { from: [0.0, 0.0], to: [10.0, 0.0], stops: stops(), extend: Extend::Reflect }, [2.0, 0.0, 10.0, 0.0, 1.0, 0.0])],
            4 => vec![fill(Paint::Radial { from: ([20.0, 15.0], 5.0), to: ([20.0, 15.0], 30.0), stops: stops(), extend: Extend::Pad }, SAME)],
            5 => vec![fill(Paint::Sweep { center: [20.0, 20.0], stops: stops(), extend: Extend::Pad }, SAME)],
            _ => vec![fill(Paint::Radial { from: ([14.0, 20.0], 0.0), to: ([20.0, 20.0], 20.0), stops: stops(), extend: Extend::Pad }, SAME)],
        }
    }
}
impl Outlines for Painted {
    fn id(&self) -> u64 { self.id }
    fn em(&self) -> f32 { 100.0 }
    fn outline(&self, _: u32, path: &mut Path) -> Result<(), libfont::error::FontError> {
        *path = Self::corners(0.0, 0.0, 40.0, 40.0);
        Ok(())
    }
    fn has_colors(&self) -> bool { true }
    fn color(&self, glyph: u32, _: f32, ink: libfont::color::Color) -> Option<Colored<'_>> {
        match glyph {
            0 => None,
            1..=6 => Some(Colored::Acts(Self::acts(glyph), [0.0, 0.0, 40.0, 40.0])),
            7 => Some(Colored::Acts(vec![Act::Fill { path: Some(Self::corners(0.0, 0.0, 40.0, 40.0)), paint: Paint::Color(ink), matrix: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0] }], [0.0, 0.0, 40.0, 40.0])),
            _ => Some(Colored::Picture { png: &self.png, left: 0.0, bottom: -4.0, scale: 5.0 }),
        }
    }
}

fn color_glyphs() -> CaseResult {
    // A picture of 8 x 8 whose rows differ.
    let dot = |x: usize, y: usize| [(x * 30) as u8, (y * 30) as u8, 90, 255];
    let image = libimg::png::Image { width: 8, height: 8, pixels: (0..64).flat_map(|i| dot(i % 8, i / 8)).collect() };
    let png = libimg_encode::encode(&image).map_err(|e| CaseError(format!("{e:?}")))?;
    let font = Painted { id: libfont::path::next_id(), png };
    let mix = |t: f64| { let t = t.clamp(0.0, 1.0); [20.0 + 220.0 * t, 10.0 + 110.0 * t, 250.0 - 250.0 * t, 255.0] };
    for glyph in 0..=8u32 {
        // At (8, 56), and so from row 16 to row 56.
        let want = |x: usize, y: usize| -> Px {
            let (u, v) = (x as f64 + 0.5 - 8.0, 56.0 - (y as f64 + 0.5));
            let inside = |x0: f64, y0: f64, x1: f64, y1: f64| u > x0 && u < x1 && v > y0 && v < y1;
            if glyph == 8 {
                if !inside(0.0, -4.0, 40.0, 36.0) { return px(paper(x, y)); }
                return dot((u / 5.0) as usize, ((36.0 - v) / 5.0) as usize).map(f64::from);
            }
            if !inside(0.0, 0.0, 40.0, 40.0) { return px(paper(x, y)); }
            match glyph {
                1 if inside(10.0, 10.0, 30.0, 20.0) => over(premultiplied(Rgba::new(0, 200, 90, 128)), 1.0, [60.0, 30.0, 200.0, 255.0]),
                1 => [60.0, 30.0, 200.0, 255.0],
                2 if inside(20.0, 5.0, 40.0, 25.0) => [60.0, 100.0 * 128.0 / 255.0, 0.0, 255.0],
                2 => [60.0, 100.0, 200.0, 255.0],
                3 => mix({ let t = ((u - 10.0) / 20.0).rem_euclid(2.0); if t > 1.0 { 2.0 - t } else { t } }),
                4 => mix(((u - 20.0).hypot(v - 15.0) - 5.0) / 25.0),
                5 => mix((v - 20.0).atan2(u - 20.0).rem_euclid(std::f64::consts::TAU) / std::f64::consts::TAU),
                6 => {
                    // The circle through this point: its middle is at 14 + 6 t, and its radius is 20 t.
                    let (p, q) = (u - 14.0, v - 20.0);
                    let (a, b, c) = (36.0 - 400.0, -12.0 * p, p * p + q * q);
                    mix((-b - (b * b - 4.0 * a * c).sqrt()) / (2.0 * a))
                }
                // One without colors is drawn in that of the text, and so is a part that asks for it.
                _ => [30.0, 20.0, 10.0, 255.0],
            }
        };
        for turn in 0..2 {
            let mut s = painted(W, H, false, paper)?;
            s.batch(|s| glyphs::draw_glyphs(s, &font, 100.0, &[Glyph { id: glyph, x: 8.2, y: 56.0 }], Rgba::new(10, 20, 30, 255)));
            // The jump where a turn begins again, and the corners of pixels in the picture, are mixed.
            let by = match glyph { 0 => 70.0, 5 => 130.0, 6 => 14.0, 8 => 31.0, _ => 4.0 };
            near(&format!("glyph {glyph}, {turn}"), &s, by, want)?;
        }
    }
    // Faint text has faint pictures too.
    let mut s = painted(W, H, false, paper)?;
    glyphs::draw_glyphs(&mut s, &font, 100.0, &[Glyph { id: 1, x: 8.0, y: 56.0 }], Rgba::new(10, 20, 30, 100));
    near("a faint glyph", &s, 3.0, |x, y| if (8..18).contains(&x) && (16..56).contains(&y) { over([60.0, 30.0, 200.0, 255.0], 100.0 / 255.0, px(paper(x, y))) } else if (8..48).contains(&x) && (16..56).contains(&y) { let mut g = [0.0; 4]; if (18..38).contains(&x) && (36..46).contains(&y) { g = over(premultiplied(Rgba::new(0, 200, 90, 128)), 1.0, [60.0, 30.0, 200.0, 255.0]); } if g[3] == 0.0 { g = [60.0, 30.0, 200.0, 255.0]; } over(g, 100.0 / 255.0, px(paper(x, y))) } else { px(paper(x, y)) })
}
