//! Glyphs with colors of their own, as emoji: layers and graphs of paint, and pictures. Each is drawn once for a font, a
//! size, and a color of the text, and kept as a picture, up to `HELD` bytes of them.

use alloc::collections::BTreeMap;
use alloc::sync::Arc;
use alloc::vec::Vec;

use breengel_system::{gpu::abi, slot::Slot};
use libfont::color::{mode, Act, Colored, Extend, Paint, Stop as Part};
use libfont::path::{Outlines, Path};

use crate::blit::{Source, Texture};
use crate::device;
use crate::glyphs::{fill_path, Glyph, Rule};
use crate::matrix::{floor, sqrt, Matrix};
use crate::paint::{self, blend, Area, Corners, Fill, Rgba, Stop, Style};
use crate::surface::{Box64, Format, Rect, Surface};

/// The most bytes of such glyphs that are kept, and the largest side of one.
pub const HELD: usize = 32 << 20;
const LARGE: i64 = 512;

/// A font, its matrix to pixels, a glyph, and the color of the text.
type Key = (u64, [u32; 4], u32, u32);
struct Kept { picture: Arc<Surface>, left: i64, top: i64, used: u64 }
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
    let longer = sqrt((a * a + b * b).max(c * c + d * d));
    let ink = [color.r, color.g, color.b, 255];
    let style = Style::opacity(color.a);
    let losses = device::losses();
    let mut plain = Vec::new();
    for g in glyphs {
        let key = (font.id(), turn.map(f32::to_bits), g.id, u32::from_be_bytes(ink));
        let mut held = CACHE.hold(device::pid(), |_| None);
        if held.as_ref().is_none_or(|c| c.losses != losses) { *held = Some(Cache { losses, ..Cache::default() }); }
        let Some(cache) = held.as_mut() else { continue };
        cache.clock += 1;
        let known = cache.all.get_mut(&key).map(|k| k.as_mut().map(|k| {
            k.used = cache.clock;
            (k.picture.clone(), k.left, k.top)
        }));
        drop(held);
        let [x, y] = m.apply(g.x.into(), g.y.into());
        let at = [floor(x + 0.5) as i64, floor(y + 0.5) as i64];
        let found = match known {
            Some(None) => { plain.push(*g); continue }
            Some(Some(k)) => Some(k),
            None => {
                let Some(what) = font.color(g.id, (f64::from(em) * longer) as f32, ink) else {
                    keep(key, None);
                    plain.push(*g);
                    continue;
                };
                let to = |x: f64, y: f64| Matrix([turn[0].into(), turn[1].into(), turn[2].into(), turn[3].into(), x, y]);
                let picture = match &what {
                    Colored::Picture { png, .. } => match libimg::Decoded::png(png).ok().and_then(|p| Texture::from_decoded(p).ok()) {
                        Some(p) => Some(p),
                        // One that cannot be read is as good as none.
                        None => { keep(key, None); plain.push(*g); continue }
                    },
                    Colored::Acts(..) => None,
                };
                let area = match (&what, &picture) {
                    (Colored::Picture { left, bottom, scale, .. }, Some(p)) => Area::new(*left, *bottom, p.width() as f32 * scale, p.height() as f32 * scale),
                    (Colored::Acts(_, b), _) => Area::new(b[0], b[1], b[2] - b[0], b[3] - b[1]),
                    _ => continue,
                };
                if !(area.w > 0.0 && area.h > 0.0 && area.w < 1e6 && area.h < 1e6) { continue; }
                let all = paint::bounds(&to(0.0, 0.0), &area);
                let (w, h) = (all.x1 - all.x0, all.y1 - all.y0);
                let put = |fb: &mut Surface, matrix: Matrix, within: Box64| {
                    let before = fb.replace_matrix(matrix);
                    match (&what, &picture) {
                        (Colored::Acts(acts, _), _) => steps(fb, &mut acts.iter(), within),
                        (_, Some(p)) => {
                            // The rows of a picture go down, and the font's units up.
                            fb.replace_matrix(matrix.with(&Matrix([1.0, 0.0, 0.0, -1.0, area.x.into(), f64::from(area.y + area.h)])));
                            paint::picture(fb, p, Area::new(0.0, 0.0, area.w, area.h), Style::PLAIN);
                        }
                        _ => {}
                    }
                    fb.replace_matrix(before);
                };
                if w > LARGE || h > LARGE {
                    let seen = all.moved(at[0], at[1]).intersect(&fb.clip_box());
                    if !seen.is_empty() {
                        let matrix = to(at[0] as f64, at[1] as f64);
                        fb.isolated(rect(&seen), style, &[], |layer| put(layer, matrix, seen));
                    }
                    continue;
                }
                match Surface::storage(w as usize, h as usize, Format::BGRA_PREMULTIPLIED) {
                    Ok(mut s) => {
                        let whole = Box64 { x0: 0, y0: 0, x1: w, y1: h };
                        s.batch(|s| put(s, to(-all.x0 as f64, -all.y0 as f64), whole));
                        if let Some(e) = s.error() { fb.fail(e); continue; }
                        let s = Arc::new(s);
                        keep(key, Some((s.clone(), all.x0, all.y0)));
                        Some((s, all.x0, all.y0))
                    }
                    Err(_) => { fb.fail(-abi::errno::ENOMEM); continue }
                }
            }
        };
        let Some((picture, left, top)) = found else { continue };
        let before = fb.replace_matrix(Matrix::IDENTITY);
        let area = Area::new((at[0] + left) as f32, (at[1] + top) as f32, picture.width() as f32, picture.height() as f32);
        let from = Area::new(0.0, 0.0, area.w, area.h);
        paint::fill_with(fb, area, Corners::SQUARE, Fill::Picture { source: &*picture, from, to: area, smooth: false, repeat: false }, style);
        fb.replace_matrix(before);
    }
    plain
}

fn keep(key: Key, what: Option<(Arc<Surface>, i64, i64)>) {
    let mut held = CACHE.hold(device::pid(), |_| None);
    let Some(cache) = held.as_mut() else { return };
    let more = what.as_ref().map_or(0, |w| size(&w.0));
    // Those that were not drawn for the longest time go, a quarter at once, so that this is done seldom.
    if cache.bytes + more > HELD || cache.all.len() >= 1 << 16 {
        let mut ages: Vec<u64> = cache.all.values().map(|k| k.as_ref().map_or(0, |k| k.used)).collect();
        ages.sort_unstable();
        let old = ages[ages.len() / 4];
        cache.all.retain(|_, k| k.as_ref().is_some_and(|k| k.used > old));
        cache.bytes = cache.all.values().flatten().map(|k| size(&k.picture)).sum();
    }
    cache.bytes += more;
    let used = cache.clock;
    cache.all.insert(key, what.map(|(picture, left, top)| Kept { picture, left, top, used }));
}

fn rect(b: &Box64) -> Rect {
    Rect { x: b.x0 as i32, y: b.y0 as i32, w: (b.x1 - b.x0) as i32, h: (b.y1 - b.y0) as i32 }
}
fn rgba(c: libfont::color::Color) -> Rgba {
    Rgba::new(c[0], c[1], c[2], c[3])
}

/// Draw steps up to the end of their group, and say in which mode that is put down.
fn steps(fb: &mut Surface, acts: &mut core::slice::Iter<'_, Act>, within: Box64) {
    while let Some(act) = acts.next() {
        match act {
            Act::Fill { path, paint, matrix } => filled(fb, path.as_ref(), paint, matrix, within),
            Act::Begin => {
                // The mode is known only at the end, so it is looked for first.
                let (mut depth, mut style) = (0u32, Style::PLAIN);
                for a in acts.clone() {
                    match a {
                        Act::Begin => depth += 1,
                        Act::End(mode) if depth == 0 => { style = Style::blend(*mode); break; }
                        Act::End(_) => depth -= 1,
                        _ => {}
                    }
                }
                fb.isolated(rect(&within), style, &[], |layer| steps(layer, acts, within));
            }
            Act::End(_) => return,
            Act::Keep(path) => fb.isolated(rect(&within), Style::blend(mode::KEEP), &[], |mask| fill_path(mask, path, Rule::NonZero, Rgba::new(0, 0, 0, 255).into(), Style::PLAIN)),
        }
    }
}

/// Fill a path, or all of `within`, by a paint that has a matrix of its own.
fn filled(fb: &mut Surface, path: Option<&Path>, what: &Paint, matrix: &[f32; 6], within: Box64) {
    if let (Some(path), Paint::Color(c)) = (path, what) {
        return fill_path(fb, path, Rule::NonZero, rgba(*c).into(), Style::PLAIN);
    }
    let [a, b, c, d, e, f] = matrix.map(f64::from);
    let own = Matrix([a, d, b, e, c, f]);
    let all = fb.matrix().with(&own);
    let (Some(back), Some(inverse)) = (all.inverse(), own.inverse()) else { return };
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
        None => paint::fill_with(fb, whole, Corners::SQUARE, fill, Style::PLAIN),
    };
    match what {
        Paint::Color(c) => fill(fb, rgba(*c).into()),
        Paint::Linear { from, to, stops, extend } => {
            let (stops, repeat) = line(stops, *extend, 0.0, 1.0);
            fill(fb, Fill::Linear { from: *from, to: *to, stops: &stops, repeat });
        }
        Paint::Sweep { center, stops, extend } => {
            // In the font's units, whose y goes up, a turn of the clock goes the other way, and begins at the bottom.
            let (stops, repeat) = line(stops, *extend, 0.0, 1.0);
            fill(fb, Fill::Conic { center: *center, start: 0.25, stops: &stops, repeat });
        }
        Paint::Radial { from, to, stops, extend } if from.0 == to.0 => {
            let most = from.1.max(to.1);
            let (stops, repeat) = line(stops, *extend, from.1 / most, to.1 / most);
            fill(fb, Fill::Radial { center: from.0, radii: [most, most], stops: &stops, repeat });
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
                Some(p) => fb.isolated(bounds, Style::PLAIN, &[], |layer| {
                    draw(layer);
                    layer.isolated(bounds, Style::blend(blend::KEEP), &[], |mask| fill_path(mask, p, Rule::NonZero, Rgba::new(0, 0, 0, 255).into(), Style::PLAIN));
                }),
            }
        }
    }
    fb.replace_matrix(before);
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
