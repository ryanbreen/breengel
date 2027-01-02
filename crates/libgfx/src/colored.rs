//! Glyphs with colors of their own, as emoji: layers and graphs of paint, and pictures. Each is drawn once for a font, a
//! size, and a color of the text, and kept as a picture, up to `HELD` bytes of them. What a glyph takes is known before any of
//! it is drawn: one that wants too much is drawn smaller and then enlarged, and where that is too much still, or anything
//! in it fails, nothing of it is drawn, and it is left to its outline. `glyphs::broken` says whether that is remembered.

use alloc::collections::BTreeMap;
use alloc::sync::Arc;
use alloc::vec::Vec;

use breengel_system::{gpu::abi::errno::ENOMEM, slot::Slot};
use libfont::color::{mode, Act, Colored, Extend, Paint, Stop as Part};
use libfont::path::{Outlines, Path};
use libfont::FontError as Error;

use crate::blit::{Source, Texture};
use crate::device;
use crate::glyphs::{broken, fill_path, Glyph, Rule};
use crate::matrix::{floor, sqrt, Matrix};
use crate::paint::{self, blend, Area, Corners, Fill, Rgba, Stop, Style};
use crate::price::Price;
use crate::surface::{pixel, Box64, Format, Rect, Surface, GROUP_DEPTH};

/// The most bytes of such glyphs that are kept, and the largest side of one.
pub const HELD: usize = 32 << 20;
const LARGE: i64 = 512;
/// The side of what is kept of a larger one that costs too much to draw each time.
const ENLARGED: f64 = 1024.0;
/// What a glyph may take, in pixels that are filled: one that is kept, and one that is drawn each time.
const ONCE: Price = Price(256 << 20);
const AGAIN: Price = Price(32 << 20);
/// A draw takes as long as so many pixels, a group as so many, and a step of a path as so many.
const DRAW: Price = Price(1 << 12);
const GROUP: Price = Price(1 << 18);
const STEP: Price = Price(1 << 4);
/// The most pixels of a picture in a font.
const PICTURE: Price = Price(16 << 20);

/// A font, its matrix to pixels, a glyph, and the color of the text.
type Key = (u64, [u32; 4], u32, u32);
struct Kept { it: Drawn, used: u64 }
/// A glyph as a picture, `by` times as large as it is to be, and where that is from the glyph's origin.
#[derive(Clone)]
struct Drawn { picture: Arc<Surface>, left: i64, top: i64, by: f64 }
enum Made {
    Kept(Drawn),
    /// It is on the surface, or nothing of it is to be seen.
    Done,
    /// It has no colors.
    Plain,
}
#[derive(Default)]
struct Cache { all: BTreeMap<Key, Option<Kept>>, bytes: usize, clock: u64, losses: u64 }
static CACHE: Slot<Option<Cache>> = Slot::new(None);

fn size(s: &Surface) -> usize {
    s.width() * s.height() * 4
}

/// Draw those of `glyphs` that have colors, and give back the others, which are drawn as outlines.
pub(crate) fn draw(fb: &mut Surface, font: &dyn Outlines, em: f32, glyphs: &[Glyph], color: Rgba) -> Vec<Glyph> {
    let m = fb.matrix();
    let scale = f64::from(em) / f64::from(font.em());
    let [a, b, c, d, _, _] = m.0;
    let turn = [(a * scale) as f32, (b * scale) as f32, (-c * scale) as f32, (-d * scale) as f32];
    let pixels = f64::from(em) * sqrt((a * a + b * b).max(c * c + d * d));
    let ink = [color.r, color.g, color.b, 255];
    let style = Style::opacity(color.a);
    let losses = device::losses();
    let clip = fb.clip_box();
    let reach = 4.0 * pixels + 2.0;
    let mut plain = Vec::new();
    for g in glyphs {
        let [x, y] = m.apply(g.x.into(), g.y.into());
        // Nothing of a glyph is farther from its origin than some ems.
        if !(x > clip.x0 as f64 - reach && x < clip.x1 as f64 + reach && y > clip.y0 as f64 - reach && y < clip.y1 as f64 + reach) { continue; }
        let at = [pixel(floor(x + 0.5)), pixel(floor(y + 0.5))];
        let key = (font.id(), turn.map(f32::to_bits), g.id, u32::from_be_bytes(ink));
        let mut held = CACHE.hold(device::pid(), |_| None);
        if held.as_ref().is_none_or(|c| c.losses != losses) { *held = Some(Cache { losses, ..Cache::default() }); }
        let Some(cache) = held.as_mut() else { continue };
        cache.clock += 1;
        let known = cache.all.get_mut(&key).map(|k| k.as_mut().map(|k| {
            k.used = cache.clock;
            k.it.clone()
        }));
        drop(held);
        let found = match known {
            Some(None) => { plain.push(*g); continue }
            Some(Some(k)) => k,
            None => match make(fb, font, g.id, turn, pixels as f32, ink, at, style) {
                Ok(Made::Kept(k)) => { keep(key, Some(k.clone())); k }
                Ok(Made::Done) => continue,
                Ok(Made::Plain) => { keep(key, None); plain.push(*g); continue }
                Err(e) => {
                    if broken(fb, &e) { keep(key, None); }
                    plain.push(*g);
                    continue;
                }
            },
        };
        let before = fb.replace_matrix(Matrix::IDENTITY);
        let Drawn { picture, left, top, by } = &found;
        let (w, h) = (picture.width() as f32, picture.height() as f32);
        let area = if *by == 1.0 {
            Area::new((at[0] + left) as f32, (at[1] + top) as f32, w, h)
        } else {
            Area::new((at[0] as f64 + *left as f64 / by) as f32, (at[1] as f64 + *top as f64 / by) as f32, (f64::from(w) / by) as f32, (f64::from(h) / by) as f32)
        };
        paint::fill_with(fb, area, Corners::SQUARE, Fill::Picture { source: &**picture, from: Area::new(0.0, 0.0, w, h), to: area, smooth: *by != 1.0, repeat: false }, style);
        fb.replace_matrix(before);
    }
    plain
}

/// Draw a glyph for the first time, as a picture that is kept. A large one is drawn on the surface where that is cheap enough.
#[allow(clippy::too_many_arguments)]
fn make(fb: &mut Surface, font: &dyn Outlines, id: u32, turn: [f32; 4], pixels: f32, ink: libfont::color::Color, at: [i64; 2], style: Style) -> Result<Made, Error> {
    let Some(what) = font.color(id, pixels, ink) else { return Ok(Made::Plain) };
    let to = |x: f64, y: f64, by: f64| Matrix([f64::from(turn[0]) * by, f64::from(turn[1]) * by, f64::from(turn[2]) * by, f64::from(turn[3]) * by, x, y]);
    let (area, picture, costs, modes) = match &what {
        Colored::Picture { png, left, bottom, scale } => {
            // Its size is in the header, before anything is unpacked.
            let side = |at: usize| png.get(at..at + 4).and_then(|b| b.try_into().ok()).map_or(u64::MAX, |b| u32::from_be_bytes(b).into());
            if Price::sides(side(16), side(20)) > PICTURE { return Err(Error::GlyphTooExpensive); }
            let p = libimg::Decoded::png(png).map_err(|e| match e {
                libimg::png::PngError::OutOfMemory => Error::Device(-ENOMEM),
                _ => Error::BadGlyph,
            })?;
            let p = Texture::from_decoded(p)?;
            (Area::new(*left, *bottom, p.width() as f32 * scale, p.height() as f32 * scale), Some(p), Vec::new(), Vec::new())
        }
        Colored::Acts(acts, b) => {
            let modes = modes(acts).ok_or(Error::GlyphTooComplex)?;
            (Area::new(b[0], b[1], b[2] - b[0], b[3] - b[1]), None, acts.iter().map(cost).collect(), modes)
        }
    };
    if !(area.w > 0.0 && area.h > 0.0 && area.w < 1e6 && area.h < 1e6 && area.x.abs() < 1e6 && area.y.abs() < 1e6) { return Err(Error::BadGlyph); }
    let put = |fb: &mut Surface, matrix: Matrix, within: Box64| {
        let before = fb.replace_matrix(matrix);
        match (&what, &picture) {
            (Colored::Acts(acts, _), _) => steps(fb, &mut acts.iter(), &mut modes.iter(), within)?,
            (_, Some(p)) => {
                // The rows of a picture go down, and the font's units up.
                fb.replace_matrix(matrix.with(&Matrix([1.0, 0.0, 0.0, -1.0, area.x.into(), f64::from(area.y + area.h)])));
                paint::picture(fb, p, Area::new(0.0, 0.0, area.w, area.h), Style::PLAIN);
            }
            _ => {}
        }
        fb.replace_matrix(before);
        Ok(())
    };
    let mut by = 1.0;
    let all = paint::bounds(&to(0.0, 0.0, 1.0), &area);
    let longest = (all.x1 - all.x0).max(all.y1 - all.y0);
    if longest > LARGE {
        let seen = all.moved(at[0], at[1]).intersect(&fb.clip_box());
        if seen.is_empty() { return Ok(Made::Done); }
        by = match &picture {
            // It is no sharper than it is in the font.
            Some(p) => (p.width().max(p.height()) as f64).clamp(64.0, ENLARGED) / longest as f64,
            None => {
                let matrix = to(at[0] as f64, at[1] as f64, 1.0);
                if price(&costs, &matrix, seen) <= AGAIN && fb.has_room(seen.x1 - seen.x0, seen.y1 - seen.y0) {
                    match fb.complete(rect(&seen), style, |layer| put(layer, matrix, seen)) {
                        // It may be the groups around it that have the room, which says nothing of the glyph.
                        Err(Error::GlyphTooExpensive) => {}
                        done => return done.map(|()| Made::Done),
                    }
                }
                ENLARGED / longest as f64
            }
        }.min(1.0);
    }
    let all = loop {
        let matrix = to(0.0, 0.0, by);
        let all = paint::bounds(&matrix, &area);
        if all.is_empty() { return Err(Error::BadGlyph); }
        if price(&costs, &matrix, all) <= ONCE { break all; }
        if all.x1 - all.x0 <= 16 && all.y1 - all.y0 <= 16 { return Err(Error::GlyphTooExpensive); }
        by *= 0.5;
    };
    let (w, h) = (all.x1 - all.x0, all.y1 - all.y0);
    let mut s = Surface::storage(w as usize, h as usize, Format::BGRA_PREMULTIPLIED)?;
    s.batch(|s| put(s, to(-all.x0 as f64, -all.y0 as f64, by), Box64 { x0: 0, y0: 0, x1: w, y1: h }))?;
    match s.error() {
        None => Ok(Made::Kept(Drawn { picture: Arc::new(s), left: all.x0, top: all.y0, by })),
        Some(e) => Err(Error::Device(e)),
    }
}

/// What a step takes: of each pixel in a box of the font's units, or of all there are, so much, and so much besides.
type Cost = (Option<Area>, u64, Price);
fn cost(act: &Act) -> Cost {
    let (path, each, besides) = match act {
        Act::Fill { path, paint: Paint::Color(_), .. } => (path.as_ref(), 1, DRAW),
        Act::Fill { path, paint: Paint::Radial { from, to, .. }, .. } if from.0 != to.0 => (path.as_ref(), RINGS as u64 + 6, GROUP * 2 + DRAW * RINGS as u64),
        Act::Fill { path: None, .. } => (None, 1, DRAW),
        Act::Fill { path, .. } => (path.as_ref(), 5, GROUP * 2),
        Act::Begin => (None, 2, GROUP),
        Act::End(_) => (None, 0, Price::NONE),
        // The mask is as large as the glyph, whatever the path is.
        Act::Keep(path) => return (None, 2, GROUP + STEP * path.steps.len() as u64),
    };
    // Each step is a line at least.
    if path.is_some_and(|p| p.steps.len() > libfont::outline::MAX_SEGMENTS) { return (None, 0, Price::MOST); }
    (path.map(around), each, besides + STEP * path.map_or(0, |p| p.steps.len() as u64))
}
fn price(costs: &[Cost], matrix: &Matrix, within: Box64) -> Price {
    costs.iter().map(|(area, each, besides)| Price::pixels(&area.map_or(within, |a| paint::bounds(matrix, &a).intersect(&within))) * *each + *besides).sum()
}
/// The box of a path's points.
fn around(path: &Path) -> Area {
    use libfont::path::Step;
    let (mut a, mut b) = ([f32::INFINITY; 2], [f32::NEG_INFINITY; 2]);
    let mut add = |p: &[f32; 2]| for i in 0..2 { (a[i], b[i]) = (a[i].min(p[i]), b[i].max(p[i])); };
    for step in &path.steps {
        match step {
            Step::Move(p) | Step::Line(p) => add(p),
            Step::Quad(p, q) => { add(p); add(q) }
            Step::Cubic(p, q, r) => { add(p); add(q); add(r) }
            Step::Close => {}
        }
    }
    if a[0] <= b[0] && a[1] <= b[1] { Area::new(a[0], a[1], b[0] - a[0], b[1] - a[1]) } else { Area::default() }
}
/// The mode of each group, which its end says, in the order in which they begin. `None` where they are too deep in each other.
fn modes(acts: &[Act]) -> Option<Vec<Style>> {
    let (mut all, mut open) = (Vec::new(), Vec::new());
    for act in acts {
        match act {
            Act::Begin => { open.push(all.len()); all.push(Style::PLAIN); }
            Act::End(mode) => if let Some(at) = open.pop() { all[at] = Style::blend(*mode) },
            _ => {}
        }
        if open.len() > GROUP_DEPTH as usize { return None; }
    }
    Some(all)
}

fn keep(key: Key, what: Option<Drawn>) {
    let mut held = CACHE.hold(device::pid(), |_| None);
    let Some(cache) = held.as_mut() else { return };
    let more = what.as_ref().map_or(0, |w| size(&w.picture));
    // Those that were not drawn for the longest time go, a quarter at once, so that this is done seldom.
    if cache.bytes + more > HELD || cache.all.len() >= 1 << 16 {
        let mut ages: Vec<u64> = cache.all.values().map(|k| k.as_ref().map_or(0, |k| k.used)).collect();
        ages.sort_unstable();
        let old = ages[ages.len() / 4];
        cache.all.retain(|_, k| k.as_ref().is_some_and(|k| k.used > old));
        cache.bytes = cache.all.values().flatten().map(|k| size(&k.it.picture)).sum();
    }
    cache.bytes += more;
    let used = cache.clock;
    cache.all.insert(key, what.map(|it| Kept { it, used }));
}

fn rect(b: &Box64) -> Rect {
    Rect { x: b.x0 as i32, y: b.y0 as i32, w: (b.x1 - b.x0) as i32, h: (b.y1 - b.y0) as i32 }
}
fn rgba(c: libfont::color::Color) -> Rgba {
    Rgba::new(c[0], c[1], c[2], c[3])
}

/// Draw steps up to the end of their group. `modes` has those of the groups that are still to come. The first that cannot be
/// drawn ends them all.
fn steps(fb: &mut Surface, acts: &mut core::slice::Iter<'_, Act>, modes: &mut core::slice::Iter<'_, Style>, within: Box64) -> Result<(), Error> {
    while let Some(act) = acts.next() {
        match act {
            Act::Fill { path, paint, matrix } => filled(fb, path.as_ref(), paint, matrix, within)?,
            Act::Begin => {
                let style = modes.next().copied().unwrap_or_default();
                fb.complete(rect(&within), style, |layer| steps(layer, acts, modes, within))?;
            }
            Act::End(_) => break,
            Act::Keep(path) => fb.complete(rect(&within), Style::blend(mode::KEEP), |mask| fill_path(mask, path, Rule::NonZero, Rgba::new(0, 0, 0, 255).into(), Style::PLAIN))?,
        }
    }
    Ok(())
}

/// Fill a path, or all of `within`, by a paint that has a matrix of its own.
fn filled(fb: &mut Surface, path: Option<&Path>, what: &Paint, matrix: &[f32; 6], within: Box64) -> Result<(), Error> {
    if let (Some(path), Paint::Color(c)) = (path, what) {
        return fill_path(fb, path, Rule::NonZero, rgba(*c).into(), Style::PLAIN);
    }
    let [a, b, c, d, e, f] = matrix.map(f64::from);
    let own = Matrix([a, d, b, e, c, f]);
    let all = fb.matrix().with(&own);
    // Nothing is drawn beyond the path.
    let within = path.map_or(within, |p| paint::bounds(&fb.matrix(), &around(p)).intersect(&within));
    if within.is_empty() { return Ok(()); }
    // A paint that falls on one line has no color anywhere, as the format says.
    let (Some(back), Some(inverse)) = (all.inverse(), own.inverse()) else { return Ok(()) };
    // All that is to be seen, in the units of the paint.
    let corners = [(within.x0, within.y0), (within.x1, within.y0), (within.x1, within.y1), (within.x0, within.y1)].map(|(x, y)| back.apply(x as f64, y as f64));
    let ends = |i: usize| corners.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), p| (a.min(p[i]), b.max(p[i])));
    let ((x0, x1), (y0, y1)) = (ends(0), ends(1));
    let whole = Area::new(x0 as f32, y0 as f32, (x1 - x0) as f32, (y1 - y0) as f32);
    let path = path.map(|p| {
        let mut p = p.clone();
        let [a, b, c, d, e, f] = inverse.0;
        p.transform(&[a, c, e, b, d, f].map(|v| v as f32));
        p
    });
    let before = fb.replace_matrix(all);
    let fill = |fb: &mut Surface, fill: Fill<'_>| match &path {
        Some(p) => fill_path(fb, p, Rule::NonZero, fill, Style::PLAIN),
        None => { paint::fill_with(fb, whole, Corners::SQUARE, fill, Style::PLAIN); Ok(()) }
    };
    match what {
        Paint::Color(c) => fill(fb, rgba(*c).into())?,
        Paint::Linear { from, to, stops, extend } => {
            let (stops, repeat) = line(stops, *extend, 0.0, 1.0);
            fill(fb, Fill::Linear { from: *from, to: *to, stops: &stops, repeat })?;
        }
        Paint::Sweep { center, stops, extend } => {
            // In the font's units, whose y goes up, a turn of the clock goes the other way, and begins at the bottom.
            let (stops, repeat) = line(stops, *extend, 0.0, 1.0);
            fill(fb, Fill::Conic { center: *center, start: 0.25, stops: &stops, repeat })?;
        }
        Paint::Radial { from, to, stops, extend } if from.0 == to.0 => {
            let most = from.1.max(to.1);
            let (stops, repeat) = line(stops, *extend, from.1 / most, to.1 / most);
            fill(fb, Fill::Radial { center: from.0, radii: [most, most], stops: &stops, repeat })?;
        }
        Paint::Radial { from, to, stops, extend } => {
            // Between circles round two points: one after the other, the largest first.
            let (stops, _) = line(stops, *extend, 0.0, 1.0);
            let at = |t: f32| {
                let k = stops.partition_point(|s| s.at <= t);
                let (Some(a), Some(b)) = (stops.get(k.wrapping_sub(1)).or(stops.first()), stops.get(k).or(stops.last())) else { return Rgba::new(0, 0, 0, 0) };
                let by = if b.at > a.at { ((t - a.at) / (b.at - a.at)).clamp(0.0, 1.0) } else { 0.0 };
                let mix = |a: u8, b: u8| (f32::from(a) + (f32::from(b) - f32::from(a)) * by + 0.5) as u8;
                Rgba::new(mix(a.color.r, b.color.r), mix(a.color.g, b.color.g), mix(a.color.b, b.color.b), mix(a.color.a, b.color.a))
            };
            let grows = to.1 >= from.1;
            let bounds = rect(&within);
            let draw = |fb: &mut Surface| {
                paint::fill_with(fb, whole, Corners::SQUARE, at(if grows { 1.0 } else { 0.0 }).into(), Style::PLAIN);
                for i in 0..=RINGS {
                    let t = i as f32 / RINGS as f32;
                    let t = if grows { 1.0 - t } else { t };
                    let mix = |a: f32, b: f32| a + (b - a) * t;
                    let (x, y, r) = (mix(from.0[0], to.0[0]), mix(from.0[1], to.0[1]), mix(from.1, to.1));
                    paint::fill_with(fb, Area::new(x - r, y - r, 2.0 * r, 2.0 * r), Corners::round(r), at(t).into(), Style::PLAIN);
                }
            };
            match &path {
                None => draw(fb),
                Some(p) => fb.complete(bounds, Style::PLAIN, |layer| {
                    draw(layer);
                    layer.complete(bounds, Style::blend(blend::KEEP), |mask| fill_path(mask, p, Rule::NonZero, Rgba::new(0, 0, 0, 255).into(), Style::PLAIN))
                })?,
            }
        }
    }
    fb.replace_matrix(before);
    Ok(())
}
/// The circles that stand for a gradient between two points.
const RINGS: usize = 64;

/// Stops with 0 at `from` and 1 at `to`, in order, and whether they repeat.
fn line(stops: &[Part], extend: Extend, from: f32, to: f32) -> (Vec<Stop>, bool) {
    let mut all: Vec<Stop> = stops.iter().map(|s| Stop { at: from + s.at * (to - from), color: rgba(s.color) }).collect();
    if to < from { all.reverse(); }
    if extend == Extend::Reflect {
        let end = all.last().map_or(0.0, |s| s.at);
        let back: Vec<Stop> = all.iter().rev().map(|s| Stop { at: 2.0 * end - s.at, ..*s }).collect();
        all.extend(back);
    }
    (all, extend != Extend::Pad)
}
