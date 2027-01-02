//! TrueType's outlines (`glyf` and `loca`), varied by `gvar`.

use alloc::vec::Vec;

use libfont::path::Path;
use libfont::FontError;

use crate::data::Data;
use crate::face::Face;
use crate::vary;

/// What one glyph may take: compound glyphs in others, their parts, and points.
const DEPTH: u32 = 8;
const PARTS: u32 = 256;
const POINTS: usize = 65_535;

/// What a glyph may still take.
struct Limits {
    parts: u32,
    moves: usize,
}

fn record(face: &Face, glyph: u16) -> Option<Data<'_>> {
    let (head, loca, glyf) = (face.table(b"head"), face.table(b"loca"), face.table(b"glyf"));
    let g = usize::from(glyph);
    let (from, to) = if head.i16(50)? == 0 {
        (usize::from(loca.u16(g * 2)?) * 2, usize::from(loca.u16(g * 2 + 2)?) * 2)
    } else {
        (loca.u32(g * 4)? as usize, loca.u32(g * 4 + 4)? as usize)
    };
    if to <= from { Some(Data(&[])) } else { glyf.part(from, (to - from).min(glyf.len().checked_sub(from)?)) }
}

/// Points of a glyph, which of them are on the curve, and the last of each contour.
#[derive(Default)]
struct Shape {
    points: Vec<[f32; 2]>,
    on: Vec<bool>,
    ends: Vec<u16>,
}

pub(crate) fn outline(face: &Face, glyph: u16, path: &mut Path) -> Result<(), FontError> {
    let mut limits = Limits { parts: PARTS, moves: vary::MOVES };
    let mut all = Shape::default();
    gather(face, glyph, 0, &mut limits, &mut all)?;
    let mut first = 0;
    for &end in &all.ends {
        let end = usize::from(end) + 1;
        let (Some(points), Some(on)) = (all.points.get(first..end), all.on.get(first..end)) else { return Err(FontError::BadGlyph) };
        Path::contour(points.iter().copied().zip(on.iter().copied()), points.len(), path);
        first = end;
    }
    Ok(())
}

/// One point of an outline, by its number.
pub(crate) fn point(face: &Face, glyph: u16, n: Option<u16>) -> Option<[f32; 2]> {
    let mut all = Shape::default();
    gather(face, glyph, 0, &mut Limits { parts: PARTS, moves: vary::MOVES }, &mut all).ok()?;
    all.points.get(usize::from(n?)).copied()
}

/// The phantom points at the left and the right of a glyph, when it is varied.
pub(crate) fn phantoms(face: &Face, glyph: u16) -> Option<[f32; 2]> {
    let d = record(face, glyph)?;
    let mut parts = PARTS;
    let mut shape = Shape::default();
    let ends = if d.len() == 0 {
        Vec::new()
    } else if d.i16(0)? >= 0 {
        simple(d, &mut shape).ok()?;
        core::mem::take(&mut shape.ends)
    } else {
        for c in components(d, &mut parts).ok()? { shape.points.push(c.place); }
        Vec::new()
    };
    let right = f32::from(face.table(b"hmtx").u16(usize::from(glyph.min(face.last_advance()?)) * 4)?);
    let n = shape.points.len();
    shape.points.extend([[0.0, 0.0], [right, 0.0], [0.0; 2], [0.0; 2]]);
    vary::outline(face.table(b"gvar"), glyph, face.place(), &mut shape.points, &ends, &mut { vary::MOVES })?;
    Some([shape.points[n][0], shape.points[n + 1][0]])
}

fn gather(face: &Face, glyph: u16, depth: u32, limits: &mut Limits, all: &mut Shape) -> Result<(), FontError> {
    let d = record(face, glyph).ok_or(FontError::GlyphOutOfRange)?;
    if d.len() == 0 {
        return Ok(());
    }
    let varied = |points: &mut Vec<[f32; 2]>, ends: &[u16], limits: &mut Limits| {
        if !face.place().is_empty() {
            let n = points.len();
            points.extend([[0.0; 2]; 4]);
            // A glyph whose changes cannot be read is drawn as it is without them.
            let _ = vary::outline(face.table(b"gvar"), glyph, face.place(), points, ends, &mut limits.moves);
            points.truncate(n);
        }
    };
    if d.i16(0).ok_or(FontError::Truncated)? >= 0 {
        let mut shape = Shape::default();
        simple(d, &mut shape)?;
        varied(&mut shape.points, &shape.ends, limits);
        let base = all.points.len();
        if base + shape.points.len() > POINTS {
            return Err(FontError::TooManyPoints);
        }
        all.ends.extend(shape.ends.iter().map(|&e| e + base as u16));
        all.points.append(&mut shape.points);
        all.on.append(&mut shape.on);
        return Ok(());
    }
    if depth >= DEPTH {
        return Err(FontError::CompoundTooDeep);
    }
    let list = components(d, &mut limits.parts)?;
    let mut places: Vec<[f32; 2]> = list.iter().map(|c| c.place).collect();
    varied(&mut places, &[], limits);
    let own = all.points.len();
    for (c, place) in list.iter().zip(&places) {
        let first = all.points.len();
        gather(face, c.glyph, depth + 1, limits, all)?;
        let [a, b, c2, d2] = c.matrix;
        for p in &mut all.points[first..] {
            *p = [p[0] * a + p[1] * c2, p[0] * b + p[1] * d2];
        }
        let by = match c.points {
            None if c.scaled => [place[0] * sqrt(a * a + b * b), place[1] * sqrt(c2 * c2 + d2 * d2)],
            None => *place,
            Some((to, from)) => {
                let (Some(to), Some(from)) = (all.points.get(own + usize::from(to)).filter(|_| own + usize::from(to) < first), all.points.get(first + usize::from(from))) else { return Err(FontError::BadGlyph) };
                [to[0] - from[0], to[1] - from[1]]
            }
        };
        for p in &mut all.points[first..] {
            *p = [p[0] + by[0], p[1] + by[1]];
        }
    }
    Ok(())
}

fn simple(d: Data, shape: &mut Shape) -> Result<(), FontError> {
    let bad = FontError::BadGlyph;
    let contours = d.u16(0).ok_or(bad)?;
    if contours == 0 {
        return Ok(());
    }
    let mut at = 10;
    for _ in 0..contours {
        let end = d.u16(at).ok_or(bad)?;
        if shape.ends.last().is_some_and(|&l| l >= end) || end == u16::MAX {
            return Err(bad);
        }
        shape.ends.push(end);
        at += 2;
    }
    let count = shape.ends.last().map_or(0, |&e| usize::from(e) + 1);
    at += 2 + usize::from(d.u16(at).ok_or(bad)?);
    if count > d.len() * 256 {
        return Err(bad);
    }
    let mut flags = Vec::with_capacity(count);
    while flags.len() < count {
        let f = d.u8(at).ok_or(bad)?;
        at += 1;
        flags.push(f);
        if f & 8 != 0 {
            let again = usize::from(d.u8(at).ok_or(bad)?);
            at += 1;
            if flags.len() + again > count {
                return Err(bad);
            }
            flags.resize(flags.len() + again, f);
        }
    }
    shape.points = alloc::vec![[0.0; 2]; count];
    for (axis, (short, same)) in [(2, 16), (4, 32)].into_iter().enumerate() {
        let mut v = 0i32;
        for (p, f) in shape.points.iter_mut().zip(&flags) {
            v += match (f & short != 0, f & same != 0) {
                (true, plus) => {
                    at += 1;
                    let n = i32::from(d.u8(at - 1).ok_or(bad)?);
                    if plus { n } else { -n }
                }
                (false, true) => 0,
                (false, false) => {
                    at += 2;
                    d.i16(at - 2).ok_or(bad)?.into()
                }
            };
            p[axis] = v as f32;
        }
    }
    shape.on = flags.iter().map(|f| f & 1 != 0).collect();
    Ok(())
}

struct Component {
    glyph: u16,
    matrix: [f32; 4],
    place: [f32; 2],
    /// The place is in the part's own, scaled units.
    scaled: bool,
    /// A point of what is there already, and one of this part that goes on it.
    points: Option<(u16, u16)>,
}
fn components(d: Data, parts: &mut u32) -> Result<Vec<Component>, FontError> {
    let bad = FontError::BadGlyph;
    let (mut all, mut at) = (Vec::new(), 10);
    loop {
        *parts = parts.checked_sub(1).ok_or(FontError::CompoundTooDeep)?;
        let (flags, glyph) = (d.u16(at).ok_or(bad)?, d.u16(at + 2).ok_or(bad)?);
        at += 4;
        let places = flags & 2 != 0;
        let (x, y) = if flags & 1 != 0 {
            at += 4;
            (d.u16(at - 4).ok_or(bad)?, d.u16(at - 2).ok_or(bad)?)
        } else {
            at += 2;
            let (x, y) = (d.u8(at - 2).ok_or(bad)?, d.u8(at - 1).ok_or(bad)?);
            if places { (i16::from(x as i8) as u16, i16::from(y as i8) as u16) } else { (x.into(), y.into()) }
        };
        let mut read = || {
            at += 2;
            d.f2dot14(at - 2).ok_or(bad)
        };
        let matrix = if flags & 8 != 0 {
            let s = read()?;
            [s, 0.0, 0.0, s]
        } else if flags & 0x40 != 0 {
            [read()?, 0.0, 0.0, read()?]
        } else if flags & 0x80 != 0 {
            [read()?, read()?, read()?, read()?]
        } else {
            [1.0, 0.0, 0.0, 1.0]
        };
        let place = if places { [f32::from(x as i16), f32::from(y as i16)] } else { [0.0; 2] };
        all.push(Component { glyph, matrix, place, scaled: flags & 0x800 != 0 && flags & 0x1000 == 0, points: (!places).then_some((x, y)) });
        if flags & 0x20 == 0 {
            return Ok(all);
        }
    }
}
/// A square root, without the standard library.
pub(crate) fn sqrt(v: f32) -> f32 {
    if v <= 0.0 || !v.is_finite() {
        return 0.0;
    }
    let mut r = f32::from_bits((v.to_bits() >> 1) + 0x1fbd_1df5);
    for _ in 0..3 { r = 0.5 * (r + v / r); }
    r
}
