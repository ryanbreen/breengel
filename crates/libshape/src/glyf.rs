//! TrueType's outlines (`glyf` and `loca`), varied by `gvar`.

use alloc::vec::Vec;

use libfont::path::Path;
use libfont::FontError;

use crate::data::{Budget, Data, Num};
use crate::face::Face;
use crate::vary;

/// What one glyph may take beside its budget: compound glyphs in others, their parts, and points.
const DEPTH: u32 = 8;
const PARTS: u32 = 256;
const POINTS: usize = 65_535;

/// The budget ran out.
const SPENT: FontError = FontError::GlyphTooComplex;

fn record<'a>(face: &'a Face, budget: &'a Budget, glyph: u16) -> Option<Data<'a>> {
    let (head, loca, glyf) = (face.table(b"head", budget), face.table(b"loca", budget), face.table(b"glyf", budget));
    let g = Num::from(glyph);
    let (from, to) = if head.i16(50)? == 0 {
        (loca.n16(g * 2)? * 2, loca.n16(g * 2 + 2)? * 2)
    } else {
        (loca.n32(g * 4)?, loca.n32(g * 4 + 4)?)
    };
    if to <= from { Some(glyf.none()) } else { glyf.part(from, (to - from).min(Num::from(glyf.len()).checked_sub(from)?)) }
}

/// Points of a glyph, which of them are on the curve, and the last of each contour.
#[derive(Default)]
struct Shape {
    points: Vec<[f32; 2]>,
    on: Vec<bool>,
    ends: Vec<u16>,
}

pub(crate) fn outline(face: &Face, budget: &Budget, glyph: u16, path: &mut Path) -> Result<(), FontError> {
    let mut all = Shape::default();
    gather(face, budget, glyph, 0, &mut { PARTS }, &mut all)?;
    budget.spend(all.points.len()).ok_or(SPENT)?;
    let mut first = 0;
    for &end in &all.ends { // paid above
        let end = usize::from(end) + 1;
        let (Some(points), Some(on)) = (all.points.get(first..end), all.on.get(first..end)) else { return Err(FontError::BadGlyph) };
        Path::contour(points.iter().copied().zip(on.iter().copied()), points.len(), path);
        first = end;
    }
    Ok(())
}

/// One point of an outline, by its number.
pub(crate) fn point(face: &Face, budget: &Budget, glyph: u16, n: Option<u16>) -> Option<[f32; 2]> {
    let mut all = Shape::default();
    gather(face, budget, glyph, 0, &mut { PARTS }, &mut all).ok()?;
    all.points.get(usize::from(n?)).copied()
}

/// The phantom points at the left and the right of a glyph, when it is varied.
pub(crate) fn phantoms(face: &Face, budget: &Budget, glyph: u16) -> Option<[f32; 2]> {
    let d = record(face, budget, glyph)?;
    let mut shape = Shape::default();
    let ends = if d.is_empty() {
        Vec::new()
    } else if d.i16(0)? >= 0 {
        simple(d, &mut shape).ok()?;
        core::mem::take(&mut shape.ends)
    } else {
        for c in components(d, &mut { PARTS }).ok()? { shape.points.push(c.place); } // PARTS at most
        Vec::new()
    };
    let right = f32::from(face.table(b"hmtx", budget).u16(Num::from(glyph.min(face.last_advance()?)) * 4)?);
    let n = shape.points.len();
    shape.points.extend([[0.0, 0.0], [right, 0.0], [0.0; 2], [0.0; 2]]);
    vary::outline(face.table(b"gvar", budget), glyph, face.place(), &mut shape.points, &ends)?;
    Some([shape.points[n][0], shape.points[n + 1][0]])
}

fn gather(face: &Face, budget: &Budget, glyph: u16, depth: u32, parts: &mut u32, all: &mut Shape) -> Result<(), FontError> {
    let d = record(face, budget, glyph).ok_or(FontError::GlyphOutOfRange)?;
    if d.is_empty() {
        return Ok(());
    }
    let varied = |points: &mut Vec<[f32; 2]>, ends: &[u16]| {
        if !face.place().is_empty() {
            let n = points.len();
            points.extend([[0.0; 2]; 4]);
            // A glyph whose changes cannot be read is drawn as it is without them.
            let _ = vary::outline(face.table(b"gvar", budget), glyph, face.place(), points, ends);
            points.truncate(n);
        }
    };
    if d.i16(0).ok_or(FontError::Truncated)? >= 0 {
        let mut shape = Shape::default();
        simple(d, &mut shape)?;
        varied(&mut shape.points, &shape.ends);
        let base = all.points.len();
        if base + shape.points.len() > POINTS {
            return Err(FontError::TooManyPoints);
        }
        budget.spend(shape.points.len()).ok_or(SPENT)?;
        all.ends.extend(shape.ends.iter().map(|&e| e.saturating_add(base as u16))); // paid above
        all.points.append(&mut shape.points);
        all.on.append(&mut shape.on);
        return Ok(());
    }
    if depth >= DEPTH {
        return Err(FontError::CompoundTooDeep);
    }
    let list = components(d, parts)?;
    let mut places: Vec<[f32; 2]> = list.iter().map(|c| c.place).collect(); // PARTS at most
    varied(&mut places, &[]);
    let own = all.points.len();
    for (c, place) in list.iter().zip(&places) { // PARTS at most
        let first = all.points.len();
        gather(face, budget, c.glyph, depth + 1, parts, all)?;
        budget.spend(2 * (all.points.len() - first)).ok_or(SPENT)?;
        let [a, b, c2, d2] = c.matrix;
        for p in &mut all.points[first..] { // paid above
            *p = [p[0] * a + p[1] * c2, p[0] * b + p[1] * d2];
        }
        let by = match c.points {
            None if c.scaled => [place[0] * sqrt(a * a + b * b), place[1] * sqrt(c2 * c2 + d2 * d2)],
            None => *place,
            Some((to, from)) => {
                let (Some(to), Some(from)) = (all.points[own..first].get(usize::from(to)), all.points[first..].get(usize::from(from))) else { return Err(FontError::BadGlyph) };
                [to[0] - from[0], to[1] - from[1]]
            }
        };
        for p in &mut all.points[first..] { // paid above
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
    let mut at = Num::from(10);
    for _ in d.budget().count(contours) {
        let end = d.u16(at).ok_or(bad)?;
        if shape.ends.last().is_some_and(|&l| l >= end) || end == u16::MAX {
            return Err(bad);
        }
        shape.ends.push(end);
        at = at + 2;
    }
    let count = shape.ends.last().map_or(0, |&e| usize::from(e) + 1);
    at = at + 2 + d.n16(at).ok_or(bad)?;
    if count > d.len() * 256 {
        return Err(bad);
    }
    // A flag may stand for many points, which have no bytes of their own.
    d.budget().spend(4 * count).ok_or(SPENT)?;
    let mut flags = Vec::with_capacity(count);
    while flags.len() < count { // reads
        let f = d.u8(at).ok_or(bad)?;
        at = at + 1;
        flags.push(f);
        if f & 8 != 0 {
            let again = d.n8(at).ok_or(bad)?.at();
            at = at + 1;
            if flags.len() + again > count {
                return Err(bad);
            }
            flags.resize(flags.len() + again, f);
        }
    }
    shape.points = alloc::vec![[0.0; 2]; count];
    for (axis, (short, same)) in [(2, 16), (4, 32)].into_iter().enumerate() { // two turns
        let mut v = 0i32;
        for (p, f) in shape.points.iter_mut().zip(&flags) { // paid above
            let (step, size) = match (f & short != 0, f & same != 0) {
                (true, plus) => {
                    let n = i32::from(d.u8(at).ok_or(bad)?);
                    (if plus { n } else { -n }, 1)
                }
                (false, true) => (0, 0),
                (false, false) => (d.i16(at).ok_or(bad)?.into(), 2),
            };
            at = at + size;
            v = v.saturating_add(step);
            p[axis] = v as f32;
        }
    }
    shape.on = flags.iter().map(|f| f & 1 != 0).collect(); // paid above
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
    let (mut all, mut at) = (Vec::new(), Num::from(10));
    loop { // PARTS at most
        *parts = parts.checked_sub(1).ok_or(FontError::CompoundTooDeep)?;
        let (flags, glyph) = (d.u16(at).ok_or(bad)?, d.u16(at + 2).ok_or(bad)?);
        at = at + 4;
        let places = flags & 2 != 0;
        let (x, y) = if flags & 1 != 0 {
            at = at + 4;
            (d.u16(at - 4).ok_or(bad)?, d.u16(at - 2).ok_or(bad)?)
        } else {
            at = at + 2;
            let (x, y) = (d.u8(at - 2).ok_or(bad)?, d.u8(at - 1).ok_or(bad)?);
            if places { (i16::from(x as i8) as u16, i16::from(y as i8) as u16) } else { (x.into(), y.into()) }
        };
        let mut read = || {
            at = at + 2;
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
    for _ in 0..3 { // three turns
        r = 0.5 * (r + v / r);
    }
    r
}
