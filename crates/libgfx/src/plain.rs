//! The nearest picture that the older pipelines make of what `paint` and `glyphs` draw, for a device that takes no `PAINT`
//! (docs/breengel.md section 26). Edges lie on whole pixels, a color is there or not, and shadows, blurs, and blend modes
//! are left out.

use alloc::vec::Vec;

use bgl::pipeline;
use breengel_system::gpu::abi::draw;

use crate::blit::{self, Source};
use crate::matrix::{floor, Matrix};
use crate::paint::{blend, bounds, corners_of, Area, Corners, Fill, Rgba, Stop, Style};
use crate::surface::{params, steps, Box64, Rect, Surface};

/// A color with alpha as one without, or none where less than half of it would be seen.
pub(crate) fn ink(color: Rgba, opacity: u8) -> Option<Rgba> {
    (u32::from(color.a) * u32::from(opacity) >= 128 * 255).then_some(Rgba { a: 255, ..color })
}

/// Gradients along or across have so many steps at most, and a picture that repeats so many copies.
const STEPS: i64 = 64;
const COPIES: i64 = 4096;
/// The longest side of a picture that is scaled.
const LONGEST: i64 = 16_384;

/// The pixels whose middle is in a level area, and at least one.
fn pixels(matrix: &Matrix, area: &Area) -> Box64 {
    let p = corners_of(matrix, area);
    let side = |at: usize| {
        let (a, b) = (p[0][at].min(p[2][at]), p[0][at].max(p[2][at]));
        let whole = |v: f64| floor(v.clamp(-1e9, 1e9) + 0.5) as i64;
        (whole(a), whole(b).max(whole(a) + 1))
    };
    let ((x0, x1), (y0, y1)) = (side(0), side(1));
    Box64 { x0, y0, x1, y1 }
}

/// Fill a box with round corners but for a hole in it, which has square ones.
pub(crate) fn fill(fb: &mut Surface, area: &Area, corners: Corners, hole: Option<Area>, fill: Fill<'_>, style: Style) {
    if style.blend >= blend::KEEP { return; }
    let matrix = fb.matrix();
    if !matrix.is_level() {
        let (Some(color), None) = (middle(&fill).and_then(|c| ink(c, style.opacity)), hole) else { return };
        return turned(fb, &matrix, area, color);
    }
    let whole = pixels(&matrix, area);
    let seen = whole.intersect(&fb.clip_box());
    if seen.is_empty() { return; }
    let parts: Vec<Box64> = match hole {
        Some(hole) => crate::shapes::minus(seen, pixels(&matrix, &hole)).collect(),
        None => alloc::vec![seen],
    };
    let radius = match corners.fitted(area) {
        [a, b, c, d] if hole.is_none() && a == b && b == c && c == d => floor(f64::from(a[0]) * matrix.0[0].abs() + 0.5) as i64,
        _ => 0,
    };
    let mut put = |color: Rgba, parts: &[Box64]| {
        let Some(color) = ink(color, style.opacity) else { return };
        if radius > 0 {
            let shape = params(&[whole.x0, whole.y0, whole.x1 - whole.x0, whole.y1 - whole.y0, radius]);
            fb.draw(pipeline::ROUNDED_RECT, color.word(), 0, steps(pipeline::ROUNDED_RECT), parts.iter().map(|p| (*p, shape)));
        } else {
            let boxes: Vec<[i32; 4]> = parts.iter().map(Box64::corners).collect();
            crate::work::add(boxes.len() as u64);
            fb.submit(|c| c.solid(color.word(), &boxes));
        }
        parts.iter().for_each(|p| fb.mark(*p));
    };
    match fill {
        Fill::Picture { source, from, to, smooth: _, repeat } => if style.opacity >= 128 {
            for part in parts {
                fb.push_clip(part.rect());
                picture(fb, source, &from, pixels(&matrix, &to), repeat);
                fb.pop_clip();
            }
        },
        Fill::Linear { from, to, stops, repeat } if (from[0] == to[0]) != (from[1] == to[1]) => {
            // In strips across its direction, each of the color that the gradient has in the strip's middle.
            let axis = usize::from(from[0] == to[0]);
            let (by, at) = ([matrix.0[0], matrix.0[3]][axis], matrix.0[4 + axis]);
            let (low, high) = if axis == 0 { (seen.x0, seen.x1) } else { (seen.y0, seen.y1) };
            let each = (high - low + STEPS - 1) / STEPS;
            let mut first = low;
            while first < high {
                let last = (first + each).min(high);
                let place = ((first + last) as f64 / 2.0 - at) / by;
                let t = (place as f32 - from[axis]) / (to[axis] - from[axis]);
                let strip = if axis == 0 { Box64 { x0: first, x1: last, ..seen } } else { Box64 { y0: first, y1: last, ..seen } };
                let cut: Vec<Box64> = parts.iter().map(|p| p.intersect(&strip)).filter(|p| !p.is_empty()).collect();
                if let (Some(color), false) = (mixed(stops, t, repeat), cut.is_empty()) { put(color, &cut); }
                first = last;
            }
        }
        other => if let Some(color) = middle(&other) { put(color, &parts) },
    }
}

/// The color that stands for a whole fill.
fn middle(fill: &Fill<'_>) -> Option<Rgba> {
    match fill {
        Fill::Color(color) => Some(*color),
        Fill::Linear { stops, .. } | Fill::Radial { stops, .. } | Fill::Conic { stops, .. } => stops.get(stops.len() / 2).map(|s| s.color),
        Fill::Picture { .. } => None,
    }
}

/// The color of a gradient at `t`.
fn mixed(stops: &[Stop], t: f32, repeat: bool) -> Option<Rgba> {
    let (first, last) = (stops.first()?, stops.last()?);
    let span = last.at - first.at;
    let t = if repeat && span > 0.0 {
        let turns = (t - first.at) / span;
        first.at + (turns - floor(turns.into()) as f32) * span
    } else { t };
    Some(match stops.iter().position(|s| t < s.at) {
        None => last.color,
        Some(0) => first.color,
        Some(i) => {
            let (a, b) = (stops[i - 1], stops[i]);
            let w = (t - a.at) / (b.at - a.at);
            let mix = |a: u8, b: u8| (f32::from(a) + (f32::from(b) - f32::from(a)) * w + 0.5) as u8;
            Rgba::new(mix(a.color.r, b.color.r), mix(a.color.g, b.color.g), mix(a.color.b, b.color.b), mix(a.color.a, b.color.a))
        }
    })
}

/// A box that is not level, as two triangles.
fn turned(fb: &mut Surface, matrix: &Matrix, area: &Area, color: Rgba) {
    let seen = bounds(matrix, area).intersect(&fb.clip_box());
    if seen.is_empty() { return; }
    let [a, b, c, d] = corners_of(matrix, area).map(|p| p.map(|v| floor(v.clamp(-1e6, 1e6)) as i64));
    for [p, q, r] in [[a, b, c], [a, c, d]] {
        fb.draw(pipeline::TRIANGLE, color.word(), 0, steps(pipeline::TRIANGLE), [(seen, params(&[p[0], p[1], q[0], q[1], r[0], r[1]]))]);
    }
    fb.mark(seen);
}

/// A picture on whole pixels, as it is or scaled to the nearest pixel.
fn picture(fb: &mut Surface, source: &dyn Source, from: &Area, to: Box64, repeat: bool) {
    let side = |low: f32, size: f32, most: usize| {
        let first = (floor(f64::from(low)).max(0.0) as i64).min(most as i64 - 1);
        (first, (floor(f64::from(size) + 0.5) as i64).clamp(1, most as i64 - first))
    };
    let ((fx, fw), (fy, fh)) = (side(from.x, from.w, source.width()), side(from.y, from.h, source.height()));
    let (w, h) = (to.x1 - to.x0, to.y1 - to.y0);
    if w > LONGEST || h > LONGEST { return; }
    let clip = fb.clip_box();
    let copies = |low: i64, high: i64, first: i64, size: i64| {
        if repeat { ((low - first).div_euclid(size), (high - 1 - first).div_euclid(size)) } else { (0, 0) }
    };
    let ((left, right), (top, bottom)) = (copies(clip.x0, clip.x1, to.x0, w), copies(clip.y0, clip.y1, to.y0, h));
    if (right - left + 1) * (bottom - top + 1) > COPIES { return; }
    let places = (top..=bottom).flat_map(|j| (left..=right).map(move |i| (i, j))).map(|(i, j)| to.moved(i * w, j * h).rect());
    let whole = Rect { x: fx as i32, y: fy as i32, w: fw as i32, h: fh as i32 };
    if !source.format().premultiplied {
        return places.for_each(|place| blit::blit_stretched(fb, source, place, whole));
    }
    if (w, h) == (fw, fh) {
        let parts: Vec<_> = places.map(|place| (place, (whole.x, whole.y))).collect();
        return blit::blit_over_parts(fb, source, &parts);
    }
    // One with alpha is scaled first, and then lies over what is there.
    match fb.layer(w, h) {
        Ok(Some(mut scaled)) => {
            let held = Box64 { x0: 0, y0: 0, x1: w, y1: h };
            scaled.start(Matrix::IDENTITY, held);
            scaled.draw(pipeline::NEAREST_SCALED, 0, source.resource(), steps(pipeline::NEAREST_SCALED), [(held, params(&[0, 0, w, h, fx, fy, fw, fh]))]);
            let parts: Vec<_> = places.map(|place| (place, (0, 0))).collect();
            blit::blit_over_parts(fb, &scaled, &parts);
            fb.fail_with(scaled.error());
            fb.give_back(scaled);
        }
        Ok(None) => {}
        Err(e) => fb.fail(e),
    }
}
const _: () = assert!(!draw::blended(pipeline::NEAREST_SCALED));
