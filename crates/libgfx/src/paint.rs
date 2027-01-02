//! What pages of text and pictures need beside the shapes of `shapes`: colors with alpha, gradients, pictures of any
//! size, shadows, and blurs, in boxes with round corners, all with smooth edges, under a matrix, and in any of the blend
//! modes of W3C's Compositing and Blending. Each call is one `PAINT` of docs/stream.md.
//!
//! Places and sizes are floats in the units of the matrix that holds (`Surface::push_matrix`), which are pixels where
//! there is none. Clips of `Surface::push_round_clip`, and those of `push_clip`, hold for everything.
//! `Surface::group` draws things together and then puts them down as one picture.

use alloc::vec::Vec;

use bgl::{paint::{self as abi_paint, block as b, flags as f, source as s}, pipeline};
use breengel_system::gpu;
use libfont::FontError;

use crate::blit::Source;
use crate::color::Color;
use crate::surface::{pixel, steps, Box64, Rect, Surface};
use crate::work;
pub use crate::matrix::Matrix;
use crate::matrix::{ceil, exp, floor, sqrt};

pub use abi_paint::blend;

/// A color with alpha, not premultiplied.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rgba {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}
impl Rgba {
    pub const fn new(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self { r, g, b, a }
    }
    /// The word of a stream for it, premultiplied.
    pub(crate) fn word(self) -> u32 {
        let part = |v: u8| (u32::from(v) * u32::from(self.a) * 2 + 255) / 510;
        part(self.b) | part(self.g) << 8 | part(self.r) << 16 | u32::from(self.a) << 24
    }
}
impl From<Color> for Rgba {
    fn from(c: Color) -> Self {
        Self::new(c.r, c.g, c.b, 255)
    }
}

/// A box in floats.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Area {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}
impl Area {
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }
    pub(crate) fn good(&self) -> bool {
        [self.x, self.y, self.w, self.h].iter().all(|v| v.abs() <= FAR) && self.w > 0.0 && self.h > 0.0
    }
    fn grown(&self, by: f32) -> Self {
        Self::new(self.x - by, self.y - by, self.w + 2.0 * by, self.h + 2.0 * by)
    }
}
impl From<Rect> for Area {
    fn from(r: Rect) -> Self {
        Self::new(r.x as f32, r.y as f32, r.w as f32, r.h as f32)
    }
}
/// No place may be farther away.
const FAR: f32 = 4_194_304.0;

/// The radii of a box's corners, across and down, from the left top one clockwise. Where two of them are longer than
/// the side between them, all are made smaller by the same factor, as CSS does.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Corners(pub [[f32; 2]; 4]);
impl Corners {
    pub const SQUARE: Self = Self([[0.0; 2]; 4]);
    pub const fn round(r: f32) -> Self {
        Self([[r, r]; 4])
    }
    fn is_square(&self) -> bool {
        self.0.iter().all(|r| !(r[0] > 0.0 && r[1] > 0.0))
    }
    pub(crate) fn fitted(self, area: &Area) -> [[f32; 2]; 4] {
        let r = self.0.map(|[x, y]| if x > 0.0 && y > 0.0 { [x.min(FAR), y.min(FAR)] } else { [0.0; 2] });
        let mut by = 1.0f32;
        for (side, length) in [(r[0][0] + r[1][0], area.w), (r[3][0] + r[2][0], area.w), (r[0][1] + r[3][1], area.h), (r[1][1] + r[2][1], area.h)] {
            if side > length { by = by.min(length / side); }
        }
        r.map(|[x, y]| {
            let (x, y) = (x * by, y * by);
            if x < TINY || y < TINY { [0.0; 2] } else { [x, y] }
        })
    }
}
const TINY: f32 = 1.0 / 1024.0;

/// A color at a place of a gradient, where 0 is its beginning and 1 its end.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stop {
    pub at: f32,
    pub color: Rgba,
}

/// What a box is filled with. Colors between two stops are mixed premultiplied.
#[derive(Clone, Copy)]
pub enum Fill<'a> {
    Color(Rgba),
    /// Along the line between two points, and the same across it.
    Linear { from: [f32; 2], to: [f32; 2], stops: &'a [Stop], repeat: bool },
    /// Out from a point to an ellipse of these radii.
    Radial { center: [f32; 2], radii: [f32; 2], stops: &'a [Stop], repeat: bool },
    /// Clockwise round a point, from `start` on, in turns: 0 is upward and 0.25 to the right.
    Conic { center: [f32; 2], start: f32, stops: &'a [Stop], repeat: bool },
    /// The part `from` of a picture, in its own pixels, over `to`. Beyond that it begins again with `repeat`, and has the
    /// pixels of its edge without. `smooth` mixes neighbors, and a smaller picture has the mean of what falls on a pixel.
    Picture { source: &'a dyn Source, from: Area, to: Area, smooth: bool, repeat: bool },
}
impl From<Color> for Fill<'_> {
    fn from(c: Color) -> Self {
        Fill::Color(c.into())
    }
}
impl From<Rgba> for Fill<'_> {
    fn from(c: Rgba) -> Self {
        Fill::Color(c)
    }
}

/// How what is drawn is put on what is there: how much of it there is, and one of `blend`'s modes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Style {
    pub opacity: u8,
    pub blend: u32,
}
impl Default for Style {
    fn default() -> Self {
        Self::PLAIN
    }
}
impl Style {
    pub const PLAIN: Self = Self { opacity: 255, blend: blend::NORMAL };
    pub const fn opacity(opacity: u8) -> Self {
        Self { opacity, ..Self::PLAIN }
    }
    pub const fn blend(blend: u32) -> Self {
        Self { blend, ..Self::PLAIN }
    }
}

/// A box, with a second one left out where a border or a shadow has its middle.
#[derive(Clone, Copy)]
struct Shape {
    area: Area,
    corners: Corners,
    hole: Option<(Area, Corners)>,
}

/// Fill a box with round corners.
pub fn fill(fb: &mut Surface, area: Area, corners: Corners, fill: impl for<'a> Into<Fill<'a>>, style: Style) {
    fill_with(fb, area, corners, fill.into(), style);
}

/// Fill a box with round corners with a gradient or a picture that is borrowed.
pub fn fill_with(fb: &mut Surface, area: Area, corners: Corners, fill: Fill<'_>, style: Style) {
    filled(fb, Shape { area, corners, hole: None }, fill, style);
}

/// Fill what is in `outer` and not in `inner`, as a border of one color all round.
pub fn ring(fb: &mut Surface, outer: (Area, Corners), inner: (Area, Corners), fill: Fill<'_>, style: Style) {
    filled(fb, Shape { area: outer.0, corners: outer.1, hole: Some(inner) }, fill, style);
}

/// Draw a picture, all of it, over `to`.
pub fn picture(fb: &mut Surface, source: &dyn Source, to: Area, style: Style) {
    let from = Area::new(0.0, 0.0, source.width() as f32, source.height() as f32);
    fill_with(fb, to, Corners::SQUARE, Fill::Picture { source, from, to, smooth: true, repeat: false }, style);
}

/// The shadow that a box throws: the box itself, blurred by a Gaussian of `sigma` (half of what CSS calls the blur's
/// radius), in `color`. Nothing is drawn inside `hole`, which for CSS is the box that throws it. The corners of the
/// shadow all have the largest of the radii.
pub fn shadow(fb: &mut Surface, area: Area, corners: Corners, sigma: f32, color: Rgba, hole: Option<(Area, Corners)>) {
    if sigma.is_nan() || sigma < LEAST_BLUR {
        return filled(fb, Shape { area, corners, hole }, Fill::Color(color), Style::PLAIN);
    }
    let around = area.grown(REACH * sigma.min(MOST_BLUR) + 1.0);
    shade(fb, Shape { area: around, corners: Corners::SQUARE, hole }, area, corners, sigma, color, 0);
}

/// The shadow that the edge of a hole throws on what is in it: everything of `area` that is not in `hole`, with that
/// edge blurred.
pub fn inner_shadow(fb: &mut Surface, area: Area, corners: Corners, hole: (Area, Corners), sigma: f32, color: Rgba) {
    if sigma.is_nan() || sigma < LEAST_BLUR {
        return ring(fb, (area, corners), hole, Fill::Color(color), Style::PLAIN);
    }
    if !hole.0.good() {
        return filled(fb, Shape { area, corners, hole: None }, Fill::Color(color), Style::PLAIN);
    }
    shade(fb, Shape { area, corners, hole: None }, hole.0, hole.1, sigma, color, f::INSIDE);
}
/// Below this a Gaussian is no wider than the edge of a shape.
const LEAST_BLUR: f32 = 0.2;
/// Above this it is the same everywhere on a screen, and a stream has no smaller number for it.
const MOST_BLUR: f32 = 46_340.0;
/// So many sigmas away nothing of a shadow is left.
const REACH: f32 = 3.0;

fn shade(fb: &mut Surface, shape: Shape, area: Area, corners: Corners, sigma: f32, color: Rgba, flags: u32) {
    if !area.good() || !gpu::paints() {
        return;
    }
    let Some(mut made) = begin(fb, &shape, Style::PLAIN) else { return };
    let radius = corners.fitted(&area).iter().flatten().fold(0.0f32, |a, &v| a.max(v)).min(area.w / 2.0).min(area.h / 2.0);
    let center = [area.x + area.w / 2.0, area.y + area.h / 2.0];
    let [xx, xy, x0, yx, yy, y0] = made.local;
    made.matrix([xx, xy, x0 - f64::from(center[0]), yx, yy, y0 - f64::from(center[1])]);
    let k = 1.0 / (sigma.min(MOST_BLUR) * core::f32::consts::SQRT_2);
    for (at, v) in [area.w / 2.0, area.h / 2.0, if radius < TINY { 0.0 } else { radius }, k].into_iter().enumerate() {
        made.block[b::FROM + at] = v.to_bits();
    }
    made.block[b::COLOR] = color.word();
    made.send(fb, s::SHADOW, flags, 0);
}

/// A block that is being written, and the rectangles that it is drawn in.
struct Made {
    block: Vec<u32>,
    flags: u32,
    rects: Vec<Box64>,
    /// From the middle of a pixel to the units of the shape.
    local: [f64; 6],
}

impl Made {
    fn matrix(&mut self, m: [f64; 6]) {
        for (to, v) in self.block[b::MATRIX..b::OPACITY].iter_mut().zip(m) {
            *to = (v.clamp(-16_777_216.0, 16_777_216.0) as f32).to_bits();
        }
    }
    /// The texels that may be read: `held` of a surface.
    fn texels(&mut self, from: &Surface, held: Box64) {
        let [x, y] = from.origin();
        self.block[b::FROM..b::TAPS].copy_from_slice(&[held.x0 - x, held.y0 - y, held.x1 - x, held.y1 - y].map(|v| v as u32));
    }
    fn stops(&mut self, stops: &[Stop], repeat: bool) -> Option<[f64; 2]> {
        let stops = &stops[..stops.len().min(abi_paint::STOPS)];
        let (first, last) = (stops.first()?, stops.last()?);
        // One that repeats goes from 0 to 1.
        let span = last.at - first.at;
        let (from, by) = if repeat && span > 0.0 { (f64::from(first.at), 1.0 / f64::from(span)) } else { (0.0, 1.0) };
        let mut before = -FAR;
        for (i, stop) in stops.iter().enumerate() {
            let at = (((f64::from(stop.at) - from) * by) as f32).clamp(-FAR, FAR).max(before);
            let inverse = if i == 0 || at - before < 1.0 / FAR { 0.0 } else { 1.0 / (at - before) };
            self.block.extend([at.to_bits(), inverse.to_bits(), stop.color.word()]);
            before = at;
        }
        self.block[b::COUNT] = stops.len() as u32;
        Some([from, by])
    }
    fn send(self, fb: &mut Surface, source: u32, flags: u32, texture: u64) {
        fb.paint(source, self.flags | flags, texture, &self.block, &self.rects);
    }
}

/// The shape's part of a block, and where it is drawn. None where nothing is to be seen.
fn begin(fb: &mut Surface, shape: &Shape, style: Style) -> Option<Made> {
    if !shape.area.good() || style.opacity == 0 || style.blend >= blend::COUNT {
        return None;
    }
    let matrix = fb.matrix();
    let inverse = matrix.inverse()?;
    let words = shape_words(&inverse, &shape.area, shape.corners);
    let seen = bounds(&matrix, &shape.area).intersect(&fb.clip_box());
    if seen.is_empty() {
        return None;
    }
    let mut block = alloc::vec![0; b::WORDS];
    block[..b::SHAPE].copy_from_slice(&words);
    let mut flags = style.blend | if fb.format().premultiplied { 0 } else { f::OPAQUE };
    let mut rects = Vec::new();
    match shape.hole.filter(|(area, _)| area.good()) {
        None => rects.push(seen),
        Some((area, corners)) => {
            flags |= f::HOLE;
            block[b::HOLE..b::MATRIX].copy_from_slice(&shape_words(&inverse, &area, corners)[6..18]);
            // What is well inside the hole is left out, where the sides are level.
            let inside = if matrix.is_level() { middle(&matrix, &area, corners) } else { Box64::EMPTY };
            rects.extend(crate::shapes::minus(seen, inside));
        }
    }
    block[b::OPACITY] = style.opacity.into();
    Some(Made { block, flags, rects, local: inverse.rows() })
}

/// The pixels of the larger of the two bars across and down a box that its round corners do not reach, without those of
/// its edges. The matrix is level.
fn middle(matrix: &Matrix, area: &Area, corners: Corners) -> Box64 {
    // A pixel each way, in the units of the box.
    let [px, py] = [matrix.0[0], matrix.0[3]].map(|v| (1.0 / v.abs()) as f32);
    let r = corners.fitted(area);
    let least = |a: f32, b: f32, more: f32| a.max(b) + more;
    let (left, right) = (least(r[0][0], r[3][0], px), least(r[1][0], r[2][0], px));
    let (top, bottom) = (least(r[0][1], r[1][1], py), least(r[3][1], r[2][1], py));
    let across = Area::new(area.x + px, area.y + top, area.w - 2.0 * px, area.h - top - bottom);
    let down = Area::new(area.x + left, area.y + py, area.w - left - right, area.h - 2.0 * py);
    let bar = if across.w.max(0.0) * across.h.max(0.0) > down.h.max(0.0) * down.w.max(0.0) { across } else { down };
    if bar.good() { within(matrix, &bar) } else { Box64::EMPTY }
}

/// A shape as a command has it, by the matrix from pixels to its own units.
pub(crate) fn shape_words(inverse: &Matrix, area: &Area, corners: Corners) -> [u32; b::SHAPE] {
    let m = inverse.rows();
    let mut v = [0f32; b::SHAPE];
    for (to, m) in v.iter_mut().zip(m) { *to = m.clamp(-16_777_216.0, 16_777_216.0) as f32; }
    (v[6], v[7], v[8], v[9]) = (area.x, area.y, area.x + area.w, area.y + area.h);
    for side in &mut v[6..10] { *side = side.clamp(-16_777_216.0, 16_777_216.0); }
    for (i, r) in corners.fitted(area).iter().enumerate() { (v[10 + 2 * i], v[11 + 2 * i]) = (r[0], r[1]); }
    let scale = |x: f64, y: f64| (1.0 / sqrt(x * x + y * y).max(1e-9)).clamp(1.0 / 65_536.0, 16_777_216.0) as f32;
    (v[18], v[19]) = (scale(m[0], m[1]), scale(m[3], m[4]));
    v.map(f32::to_bits)
}

pub(crate) fn corners_of(matrix: &Matrix, area: &Area) -> [[f64; 2]; 4] {
    let (x0, y0, x1, y1) = (area.x, area.y, area.x + area.w, area.y + area.h);
    [[x0, y0], [x1, y0], [x1, y1], [x0, y1]].map(|[x, y]| matrix.apply(x.into(), y.into()))
}
fn least_and_most(points: [[f64; 2]; 4], at: usize) -> (f64, f64) {
    points.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), p| (a.min(p[at]), b.max(p[at])))
}
/// The pixels that an area touches.
pub(crate) fn bounds(matrix: &Matrix, area: &Area) -> Box64 {
    let p = corners_of(matrix, area);
    let ((x0, x1), (y0, y1)) = (least_and_most(p, 0), least_and_most(p, 1));
    // An edge that turns covers a little of the next pixel too.
    let more = if matrix.is_level() { 0.0 } else { 0.5 };
    Box64 { x0: pixel(floor(x0 - more + 1e-4)), y0: pixel(floor(y0 - more + 1e-4)), x1: pixel(ceil(x1 + more - 1e-4)), y1: pixel(ceil(y1 + more - 1e-4)) }
}
/// The pixels that are all inside an area, whose sides are level.
pub(crate) fn within(matrix: &Matrix, area: &Area) -> Box64 {
    let p = corners_of(matrix, area);
    let ((x0, x1), (y0, y1)) = (least_and_most(p, 0), least_and_most(p, 1));
    let b = Box64 { x0: pixel(ceil(x0)), y0: pixel(ceil(y0)), x1: pixel(floor(x1)), y1: pixel(floor(y1)) };
    if b.is_empty() { Box64::EMPTY } else { b }
}

fn filled(fb: &mut Surface, shape: Shape, fill: Fill<'_>, style: Style) {
    if let Fill::Color(color) = fill {
        if color.a == 0 && style.blend < blend::KEEP { return; }
        // A box on whole pixels is a rectangle of the catalog, which costs the least.
        if shape.hole.is_none() && shape.corners.is_square() && style == Style::PLAIN && shape.area.good() && fb.matrix().is_level() {
            let (out, inner) = (bounds(&fb.matrix(), &shape.area), within(&fb.matrix(), &shape.area));
            if out == inner {
                let seen = out.intersect(&fb.clip_box());
                if seen.is_empty() { return; }
                let pipe = if color.a == 255 { pipeline::SOLID } else { pipeline::SOLID_OVER };
                if color.a == 255 || gpu::paints() {
                    work::add(1);
                    if color.a == 255 { fb.submit(|c| c.solid(color.word(), &[seen.corners()])) } else { fb.draw(pipe, color.word(), 0, steps(pipe), [(seen, [0; 16])]) }
                    return fb.mark(seen);
                }
            }
        }
    }
    if !gpu::paints() {
        if shape.area.good() { crate::plain::fill(fb, &shape.area, shape.corners, shape.hole.map(|h| h.0).filter(Area::good), fill, style); }
        return;
    }
    if let Fill::Picture { source, from, to, smooth, repeat } = fill {
        return pictured(fb, shape, Has { source, size: [source.width(), source.height()], edges: false }, from, to, smooth, repeat, style);
    }
    let Some(mut made) = begin(fb, &shape, style) else { return };
    if let (Fill::Color(Rgba { a: 255, .. }), Style::PLAIN, None, true) = (fill, style, shape.hole, fb.matrix().is_level()) {
        let middle = middle(&fb.matrix(), &shape.area, shape.corners).intersect(&fb.clip_box());
        if middle.x1 - middle.x0 > 64 && middle.y1 - middle.y0 > 64 {
            let whole = core::mem::take(&mut made.rects);
            made.rects.extend(whole.into_iter().flat_map(|r| crate::shapes::minus(r, middle)));
            if let Fill::Color(color) = fill {
                work::add(1);
                fb.submit(|c| c.solid(color.word(), &[middle.corners()]));
            }
        }
    }
    let [xx, xy, x0, yx, yy, y0] = made.local;
    let repeats = |repeat: bool| if repeat { f::REPEAT } else { 0 };
    match fill {
        Fill::Color(color) => {
            made.block[b::COLOR] = color.word();
            made.send(fb, s::COLOR, 0, 0);
        }
        Fill::Linear { from, to, stops, repeat } => {
            let Some([first, by]) = made.stops(stops, repeat) else { return };
            let (fx, fy) = (f64::from(from[0]), f64::from(from[1]));
            let (dx, dy) = (f64::from(to[0]) - fx, f64::from(to[1]) - fy);
            let square = dx * dx + dy * dy;
            // Both points in one place: everything is beyond the end.
            let (dx, dy, at) = if square > 1e-12 { (dx / square, dy / square, 0.0) } else { (0.0, 0.0, 2.0) };
            let row = [xx * dx + yx * dy, xy * dx + yy * dy, (x0 - fx) * dx + (y0 - fy) * dy + at - first];
            made.matrix([row[0] * by, row[1] * by, row[2] * by, 0.0, 0.0, 0.0]);
            made.send(fb, s::LINEAR, repeats(repeat), 0);
        }
        Fill::Radial { center, radii, stops, repeat } => {
            // The stops of one that repeats are moved by the command alone where they begin at 0.
            let Some([first, by]) = made.stops(stops, repeat) else { return };
            if first != 0.0 {
                return spread_rings(fb, shape, center, radii, stops, style);
            }
            let [rx, ry] = radii.map(|r| by / f64::from(r.max(1e-6)));
            let (cx, cy) = (f64::from(center[0]), f64::from(center[1]));
            made.matrix([xx * rx, xy * rx, (x0 - cx) * rx, yx * ry, yy * ry, (y0 - cy) * ry]);
            made.send(fb, s::RADIAL, repeats(repeat), 0);
        }
        Fill::Conic { center, start, stops, repeat } => {
            let wound = if repeat { unrolled(stops) } else { stops.to_vec() };
            if made.stops(&wound, false).is_none() { return; }
            // Turned so that the source's own 0, to the right, is where this one begins.
            let (sin, cos) = crate::matrix::sin_cos(f64::from(start) - 0.25);
            let (cx, cy) = (f64::from(center[0]), f64::from(center[1]));
            let (x, y) = ([xx, xy, x0 - cx], [yx, yy, y0 - cy]);
            let u = [0, 1, 2].map(|i| x[i] * cos + y[i] * sin);
            let v = [0, 1, 2].map(|i| y[i] * cos - x[i] * sin);
            made.matrix([u[0], u[1], u[2], v[0], v[1], v[2]]);
            made.send(fb, s::CONIC, 0, 0);
        }
        Fill::Picture { .. } => {}
    }
}

/// The stops of a gradient that repeats, over 0 to 1, as many as a command may have.
fn unrolled(stops: &[Stop]) -> Vec<Stop> {
    let (Some(first), Some(last)) = (stops.first(), stops.last()) else { return Vec::new() };
    let span = last.at - first.at;
    if !(span > 1e-4) { return stops.to_vec(); }
    let mut out: Vec<Stop> = Vec::new();
    let mut turn = floor(f64::from((0.0 - first.at) / span)) as f32;
    while first.at + turn * span < 1.0 {
        for stop in stops {
            let at = stop.at + turn * span;
            let next = Stop { at, ..*stop };
            // Of those before 0 and after 1 one each is needed.
            if at <= 0.0 && out.len() == 1 && out[0].at < at { out[0] = next } else { out.push(next) }
            if at >= 1.0 || out.len() == abi_paint::STOPS { return out; }
        }
        turn += 1.0;
    }
    out
}

/// A repeating radial gradient whose first stop is not in its center, by stops out to the farthest corner.
fn spread_rings(fb: &mut Surface, shape: Shape, center: [f32; 2], radii: [f32; 2], stops: &[Stop], style: Style) {
    let far = corners_of(&Matrix::IDENTITY, &shape.area).iter().fold(0.0f64, |far, p| {
        let (x, y) = ((p[0] - f64::from(center[0])) / f64::from(radii[0].max(1e-6)), (p[1] - f64::from(center[1])) / f64::from(radii[1].max(1e-6)));
        far.max(sqrt(x * x + y * y))
    }) as f32;
    let far = far.max(1e-3);
    let near: Vec<Stop> = stops.iter().map(|s| Stop { at: s.at / far, ..*s }).collect();
    let wound = unrolled(&near);
    filled(fb, shape, Fill::Radial { center, radii: radii.map(|r| r * far), stops: &wound, repeat: false }, style);
}

#[allow(clippy::too_many_arguments)]
/// A picture, how much of it from its left top corner counts, and whether the pixels of its edge are seen beyond it. They
/// stay as they are then when it is shrunk.
#[derive(Clone, Copy)]
struct Has<'a> {
    source: &'a dyn Source,
    size: [usize; 2],
    edges: bool,
}

#[allow(clippy::too_many_arguments)]
fn pictured(fb: &mut Surface, shape: Shape, has: Has, from: Area, to: Area, smooth: bool, repeat: bool, style: Style) {
    let Has { source, size: [width, height], .. } = has;
    if !from.good() || !to.good() { return; }
    let whole = from;
    let (from, to) = had(has.size, from, to);
    let edges = !repeat && (has.edges || from != whole);
    let Some(mut made) = begin(fb, &shape, style) else { return };
    let [xx, xy, x0, yx, yy, y0] = made.local;
    let (sx, sy) = (f64::from(from.w) / f64::from(to.w), f64::from(from.h) / f64::from(to.h));
    let m = [xx * sx, xy * sx, (x0 - f64::from(to.x)) * sx + f64::from(from.x), yx * sy, yy * sy, (y0 - f64::from(to.y)) * sy + f64::from(from.y)];
    // The texels across a pixel.
    let many = sqrt((m[0] * m[0] + m[1] * m[1]).max(m[3] * m[3] + m[4] * m[4]));
    const MOST: f64 = 2.0 * abi_paint::TAPS as f64;
    // One that is a single texel has the same color wherever it is read, however small it is drawn.
    if smooth && many > MOST && (from.w > 1.0 || from.h > 1.0) {
        // So small that a pixel has more texels than a command reads: shrink it before, each time to a fifth or less.
        let by = ceil(many / 4.0).min(MOST);
        // Around what goes on at its edge there is a pixel more, of nothing but that.
        let more = |at_edge: bool| if edges && at_edge { by as f32 } else { 0.0 };
        let [left, top] = [more(from.x <= 0.0), more(from.y <= 0.0)];
        let [right, bottom] = [more(from.x + from.w >= width as f32), more(from.y + from.h >= height as f32)];
        let wide = Area::new(from.x - left, from.y - top, from.w + left + right, from.h + top + bottom);
        let (tx, ty) = ((1.0 / sx) as f32, (1.0 / sy) as f32);
        let onto = if edges { Area::new(to.x - left * tx, to.y - top * ty, wide.w * tx, wide.h * ty) } else { to };
        let size = |v: f32| (ceil(f64::from(v) / by) as usize).clamp(1, crate::surface::MAX_DIMENSION);
        let (w, h) = (size(wide.w), size(wide.h));
        let held = Box64 { x0: 0, y0: 0, x1: w as i64, y1: h as i64 };
        match fb.layer(held) {
            Ok(Some(mut small)) => {
                small.start(Matrix::IDENTITY, held);
                small.wipe(held);
                let all = Area::new(0.0, 0.0, w as f32, h as f32);
                pictured(&mut small, Shape { area: all, corners: Corners::SQUARE, hole: None }, has, wide, all, true, false, Style::PLAIN);
                pictured(fb, shape, Has { source: &small, size: [w, h], edges }, all, onto, true, repeat, style);
                fb.fail_with(small.settle());
                fb.give_back(small);
                return;
            }
            Err(e) => return fb.fail(e),
            // Groups have no more room: what one step reads of it stands for the rest.
            Ok(None) => {}
        }
    }
    made.matrix(m);
    let side = |low: f32, size: f32, most: usize| {
        let first = (floor(f64::from(low)).max(0.0) as u32).min(most as u32 - 1);
        [first, (ceil(f64::from(low) + f64::from(size)).max(0.0) as u32).clamp(first + 1, most as u32)]
    };
    let ([left, right], [top, bottom]) = (side(from.x, from.w, width), side(from.y, from.h, height));
    made.block[b::FROM..b::TAPS].copy_from_slice(&[left, top, right, bottom]);
    made.block[b::TAPS] = if smooth { (ceil(many * 0.75 - 0.01).max(1.0) as u32).min(abi_paint::TAPS) } else { 1 };
    let flags = if repeat { f::REPEAT } else { 0 } | if smooth { 0 } else { f::NEAREST } | if source.format().premultiplied { 0 } else { f::SOLID };
    made.send(fb, s::PICTURE, flags, source.resource());
}

/// The same scale and place for the part of `from` that a picture of this size has: beyond it there are only the pixels of its edge.
fn had([width, height]: [usize; 2], from: Area, to: Area) -> (Area, Area) {
    let side = |low: f32, size: f32, most: usize, at: f32, over: f32| {
        let most = most as f32;
        if low >= 0.0 && low + size <= most { return (low, size, at, over); }
        let (first, end) = (low.max(0.0), (low + size).min(most));
        let (first, count) = if end - first > 0.0 { (first, end - first) } else { (low.clamp(0.0, most - 1.0), 1.0) };
        let by = f64::from(over) / f64::from(size);
        (first, count, (f64::from(at) + (f64::from(first) - f64::from(low)) * by) as f32, (f64::from(count) * by) as f32)
    };
    let (x, w, tx, tw) = side(from.x, from.w, width, to.x, to.w);
    let (y, h, ty, th) = side(from.y, from.h, height, to.y, to.h);
    (Area::new(x, y, w, h), Area::new(tx, ty, tw, th))
}

/// What is done to a group before it is put down.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Filter {
    /// Blurred by a Gaussian of this sigma, in pixels. It costs the same for every sigma.
    Blur(f32),
    /// A blurred copy of it in one color under it, moved by so many pixels.
    Shadow { x: f32, y: f32, sigma: f32, color: Rgba },
}

/// Where a group is drawn: in a layer, of which the box is lent to it, or not at all, as nothing of it is to be seen, or groups have
/// no more room.
enum Place { Layer(Surface, Box64), Nowhere, Crowded }

impl Surface {
    /// Draw what `draw` draws as one picture, in this surface's own coordinates, and put that down by `style`. Only
    /// what lies in `bounds`, which are pixels, and in the clip is kept, and only that takes memory. Clips and the matrix hold inside too.
    ///
    /// Groups that are deeper in each other, or larger together, than `surface::GROUP_DEPTH` and `GROUP_PIXELS` let them be have
    /// no picture of their own, and on a device without paints none has. What is in one is then drawn as it is, without mode and
    /// filters, where at least half of it would be seen through its opacity and those of such groups around it, and is left out where
    /// less would be: of the two this is nearer to what each pixel should have. One that only takes away is left out.
    pub fn group<R>(&mut self, bounds: Rect, style: Style, filters: &[Filter], draw: impl FnOnce(&mut Surface) -> R) -> R {
        if style == Style::PLAIN && filters.is_empty() {
            // Drawn together or one by one, it is the same.
            self.push_clip(bounds);
            let result = draw(self);
            self.pop_clip();
            return result;
        }
        self.isolated(bounds, style, filters, draw)
    }

    /// The same where what is drawn does not go on what is here even with a plain style, as when a part is taken away.
    pub(crate) fn isolated<R>(&mut self, bounds: Rect, style: Style, filters: &[Filter], draw: impl FnOnce(&mut Surface) -> R) -> R {
        let place = self.place(bounds, style, filters).unwrap_or_else(|e| {
            self.fail(e);
            Place::Crowded
        });
        let through = match place {
            Place::Layer(mut layer, held) => {
                let result = draw(&mut layer);
                self.put_down(layer, held, style, filters);
                return result;
            }
            Place::Nowhere => 0.0,
            // What only takes away would paint.
            Place::Crowded if style.blend >= blend::KEEP => 0.0,
            Place::Crowded => self.through() * f32::from(style.opacity) / 255.0,
        };
        self.push_clip(if through >= 0.5 { bounds } else { Rect::new(0, 0, 0, 0) });
        let before = self.seen_through(through);
        let result = draw(self);
        self.seen_through(before);
        self.pop_clip();
        result
    }

    /// The same for what may fail. Nothing of it is put down then, nor where groups have no more room.
    pub(crate) fn complete(&mut self, bounds: Rect, style: Style, draw: impl FnOnce(&mut Surface) -> Result<(), FontError>) -> Result<(), FontError> {
        match self.place(bounds, style, &[]) {
            Ok(Place::Layer(mut layer, held)) => {
                let done = draw(&mut layer).and_then(|()| layer.settle().map_or(Ok(()), |e| Err(FontError::Device(e))));
                if done.is_ok() { self.put_down(layer, held, style, &[]) } else { self.give_back(layer) }
                done
            }
            Ok(Place::Nowhere) => Ok(()),
            Ok(Place::Crowded) => Err(FontError::GlyphTooExpensive),
            Err(e) => Err(FontError::Device(e)),
        }
    }

    /// Where a group is drawn.
    fn place(&mut self, bounds: Rect, style: Style, filters: &[Filter]) -> Result<Place, i64> {
        let reach = filters.iter().map(|f| match f {
            Filter::Blur(sigma) => REACH * sigma,
            Filter::Shadow { x, y, sigma, .. } => x.abs().max(y.abs()) + REACH * sigma,
        }).fold(0.0f32, |a, b| a + b.max(0.0)).min(4096.0);
        let reach = ceil(reach.into()) as i64;
        let seen = self.clip_box();
        let all = Box64::wide(0, 0, self.width() as i64, self.height() as i64);
        let wide = Box64 { x0: seen.x0 - reach, y0: seen.y0 - reach, x1: seen.x1 + reach, y1: seen.y1 + reach };
        // What is drawn beyond the clip may come into it by a filter. What is beyond the surface is not known.
        let inside = Box64::of(bounds.x, bounds.y, bounds.w, bounds.h).intersect(&wide).intersect(&all);
        let held = Box64 { x0: inside.x0 - reach, y0: inside.y0 - reach, x1: inside.x1 + reach, y1: inside.y1 + reach }.intersect(&all);
        if seen.is_empty() || inside.is_empty() || style.opacity == 0 || style.blend >= blend::COUNT { return Ok(Place::Nowhere); }
        if !gpu::paints() { return Ok(Place::Crowded); }
        let Some(mut layer) = self.layer(held)? else { return Ok(Place::Crowded) };
        layer.start(self.matrix(), held);
        layer.wipe(held);
        layer.push_clip(Rect { x: inside.x0 as i32, y: inside.y0 as i32, w: (inside.x1 - inside.x0) as i32, h: (inside.y1 - inside.y0) as i32 });
        Ok(Place::Layer(layer, held))
    }

    /// The end of a group that has a layer.
    fn put_down(&mut self, mut layer: Surface, held: Box64, style: Style, filters: &[Filter]) {
        layer.start(Matrix::IDENTITY, held);
        for filter in filters {
            layer = match *filter {
                Filter::Blur(sigma) => { self.blurred(&mut layer, held, sigma, false); layer }
                Filter::Shadow { x, y, sigma, color } => {
                    let Ok(Some(mut below)) = self.layer(held) else { continue };
                    below.start(Matrix::IDENTITY, held);
                    below.wipe(held);
                    below.put(&layer, held, [x, y], Style::PLAIN, Some(color));
                    self.blurred(&mut below, held, sigma, false);
                    below.put(&layer, held, [0.0; 2], Style::PLAIN, None);
                    self.fail_with(layer.settle());
                    self.give_back(layer);
                    below
                }
            };
        }
        self.put(&layer, held, [0.0; 2], style, None);
        self.fail_with(layer.settle());
        self.give_back(layer);
    }

    /// Blur what is already in this surface inside a box with round corners, as frosted glass does.
    pub fn blur_behind(&mut self, area: Area, corners: Corners, sigma: f32) {
        if !gpu::paints() { return; }
        let seen = bounds(&self.matrix(), &area).intersect(&self.clip_box());
        if !area.good() || seen.is_empty() || sigma.is_nan() || sigma < LEAST_BLUR { return; }
        let reach = ceil(f64::from(REACH * sigma.min(1024.0))) as i64;
        // In a group nothing is known beyond the group.
        let held = Box64 { x0: seen.x0 - reach, y0: seen.y0 - reach, x1: seen.x1 + reach, y1: seen.y1 + reach }.intersect(&self.held());
        let mut layer = match self.layer(held) {
            Ok(Some(layer)) => layer,
            Ok(None) => return,
            Err(e) => return self.fail(e),
        };
        layer.start(Matrix::IDENTITY, held);
        self.blurred(&mut layer, held, sigma, true);
        self.push_round_clip(area, corners);
        self.put(&layer, held, [0.0; 2], Style::PLAIN, None);
        self.pop_clip();
        self.fail_with(layer.settle());
        self.give_back(layer);
    }

    /// Put `held` of a layer down here, moved by some pixels, or as so much of a color. The matrix does not hold.
    pub(crate) fn put(&mut self, layer: &Surface, held: Box64, by: [f32; 2], style: Style, color: Option<Rgba>) {
        let kept = self.replace_matrix(Matrix::IDENTITY);
        let area = Area::new(held.x0 as f32 + by[0], held.y0 as f32 + by[1], (held.x1 - held.x0) as f32, (held.y1 - held.y0) as f32);
        let shape = Shape { area, corners: Corners::SQUARE, hole: None };
        if let Some(mut made) = begin(self, &shape, style) {
            let [x, y] = layer.origin();
            made.matrix([1.0, 0.0, -f64::from(by[0]) - x as f64, 0.0, 1.0, -f64::from(by[1]) - y as f64]);
            made.texels(layer, held);
            made.block[b::TAPS] = 1;
            // On whole pixels one texel is enough.
            let whole = by.iter().all(|&v| f64::from(v) == floor(f64::from(v)));
            let mut flags = if whole { f::NEAREST } else { 0 };
            if let Some(color) = color {
                made.block[b::COLOR] = color.word();
                flags |= f::ALPHA;
            }
            made.send(self, s::PICTURE, flags, layer.handle());
        }
        self.replace_matrix(kept);
    }

    /// Blur `held` of a layer, or with `here` of this surface, into the layer. Beyond `held` its edge goes on.
    fn blurred(&mut self, layer: &mut Surface, held: Box64, sigma: f32, here: bool) {
        if sigma.is_nan() || sigma < LEAST_BLUR { return; }
        let sigma = f64::from(sigma.min(1024.0));
        // Smaller until the Gaussian is at most 4 pixels wide, so that a pixel never reads more than 25.
        let mut by = 1i64;
        while sigma / by as f64 > 4.0 { by *= 2; }
        let (w, h) = ((held.x1 - held.x0 + by - 1) / by, (held.y1 - held.y0 + by - 1) / by);
        let small = Box64 { x0: 0, y0: 0, x1: w, y1: h };
        // Making it smaller and larger again blurs a little by itself.
        let narrow = sigma / by as f64;
        let weights = gaussian(sqrt((narrow * narrow - if by > 1 { 0.25 } else { 0.0 }).max(0.01)));
        // Where groups have no more room it stays as it is.
        let mut small_layer = || self.layer(small).unwrap_or_else(|e| { self.fail(e); None });
        let Some(mut one) = small_layer() else { return self.unblurred(layer, held, here) };
        one.start(Matrix::IDENTITY, small);
        if by == 1 {
            convolve(if here { self } else { layer }, held, &mut one, small, &weights, 0);
            layer.wipe(held);
            convolve(&one, small, layer, held, &weights, f::DOWN);
            self.fail_with(one.settle());
            return self.give_back(one);
        }
        let Some(mut two) = small_layer() else {
            self.give_back(one);
            return self.unblurred(layer, held, here);
        };
        two.start(Matrix::IDENTITY, small);
        one.wipe(small);
        let from = Area::new(held.x0 as f32, held.y0 as f32, (w * by) as f32, (h * by) as f32);
        let all = Area::new(0.0, 0.0, w as f32, h as f32);
        pictured_from(&mut one, Shape { area: all, corners: Corners::SQUARE, hole: None }, if here { self } else { layer }, from, all, held);
        convolve(&one, small, &mut two, small, &weights, 0);
        convolve(&two, small, &mut one, small, &weights, f::DOWN);
        layer.wipe(held);
        pictured_from(layer, Shape { area: from, corners: Corners::SQUARE, hole: None }, &one, all, from, small);
        for mut s in [one, two] { self.fail_with(s.settle()); self.give_back(s); }
    }
    /// What `blurred` leaves in the layer where it has no room to blur.
    fn unblurred(&mut self, layer: &mut Surface, held: Box64, here: bool) {
        if !here { return; }
        layer.wipe(held);
        layer.put(self, held, [0.0; 2], Style::PLAIN, None);
    }
}

/// As `pictured` of a surface, smoothly and without a second step, reading nothing of it outside `inside`.
fn pictured_from(fb: &mut Surface, shape: Shape, source: &Surface, from: Area, to: Area, inside: Box64) {
    let Some(mut made) = begin(fb, &shape, Style::PLAIN) else { return };
    let (sx, sy) = (f64::from(from.w) / f64::from(to.w), f64::from(from.h) / f64::from(to.h));
    let [x, y] = source.origin().map(|v| v as f64);
    made.matrix([sx, 0.0, f64::from(from.x) - x - f64::from(to.x) * sx, 0.0, sy, f64::from(from.y) - y - f64::from(to.y) * sy]);
    made.texels(source, inside);
    made.block[b::TAPS] = (ceil(sx / 2.0) as u32).clamp(1, abi_paint::TAPS);
    let solid = if source.format().premultiplied { 0 } else { f::SOLID };
    made.send(fb, s::PICTURE, solid, source.handle());
}

/// The weights of a Gaussian in 65,536ths: of the middle, and of each step away from it.
fn gaussian(sigma: f64) -> Vec<u32> {
    let reach = (ceil(3.0 * sigma) as usize).clamp(1, abi_paint::WEIGHTS - 1);
    let each: Vec<f64> = (0..=reach).map(|i| exp(-((i * i) as f64) / (2.0 * sigma * sigma))).collect();
    let all = each[0] + 2.0 * each[1..].iter().sum::<f64>();
    let mut weights: Vec<u32> = each.iter().map(|v| (v / all * 65_536.0 + 0.5) as u32).collect();
    weights[0] = 65_536 - 2 * weights[1..].iter().sum::<u32>();
    weights
}

/// Blur `there` of a surface across, or down, into `here` of another, which is as large.
fn convolve(from: &Surface, there: Box64, to: &mut Surface, here: Box64, weights: &[u32], flags: u32) {
    let area = Area::new(here.x0 as f32, here.y0 as f32, (here.x1 - here.x0) as f32, (here.y1 - here.y0) as f32);
    to.wipe(here);
    let Some(mut made) = begin(to, &Shape { area, corners: Corners::SQUARE, hole: None }, Style::PLAIN) else { return };
    let [x, y] = from.origin();
    made.matrix([1.0, 0.0, (there.x0 - here.x0 - x) as f64, 0.0, 1.0, (there.y0 - here.y0 - y) as f64]);
    made.texels(from, there);
    made.block[b::COUNT] = weights.len() as u32;
    made.block.extend_from_slice(weights);
    made.send(to, s::BLUR, flags, from.handle());
}
