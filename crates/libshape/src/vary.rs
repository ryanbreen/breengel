//! Variable fonts: where a font is between its designs, and what that changes (OpenType's `fvar`, `avar`, the item
//! variation store, and the tuples of `gvar`).

use alloc::vec::Vec;

use crate::data::Data;
use crate::Tag;

/// A way in which a font can be varied, as its weight.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Axis {
    pub tag: Tag,
    pub least: f32,
    pub normal: f32,
    pub most: f32,
    /// The font's maker does not want it shown to a user.
    pub hidden: bool,
}

/// The most axes that a font may have, and the most regions that one change may depend on.
pub(crate) const AXES: usize = 64;
const REGIONS: usize = 4096;
/// How many moves of points one glyph's variation may take.
pub(crate) const MOVES: usize = 4_000_000;

pub(crate) fn axes(fvar: Data) -> Vec<Axis> {
    let read = || {
        let (at, count, size) = (fvar.u16(4)?, fvar.u16(8)?, fvar.u16(10)?);
        let mut all = Vec::new();
        for i in 0..usize::from(count).min(AXES) {
            let a = fvar.from(usize::from(at) + i * usize::from(size))?;
            let (least, normal, most) = (a.fixed(4)?, a.fixed(8)?, a.fixed(12)?);
            all.push(Axis { tag: a.tag(0)?, least: least.min(normal), normal, most: most.max(normal), hidden: a.u16(16)? & 1 != 0 });
        }
        Some(all)
    };
    read().unwrap_or_default()
}

/// Where the font is on each axis, from -1 to 1, for the values that are asked for.
pub(crate) fn place(axes: &[Axis], avar: Data, wanted: &[(Tag, f32)]) -> Vec<f32> {
    let mut map = avar.from(8);
    axes.iter().map(|axis| {
        let v = wanted.iter().rev().find(|w| w.0 == axis.tag && w.1.is_finite()).map_or(axis.normal, |w| w.1.clamp(axis.least, axis.most));
        let mut at = if v < axis.normal { (v - axis.normal) / (axis.normal - axis.least) } else if v > axis.normal { (v - axis.normal) / (axis.most - axis.normal) } else { 0.0 };
        // The map of this axis: pairs of a place and what it becomes, with lines between.
        if let Some(m) = map {
            let count = usize::from(m.u16(0).unwrap_or(0));
            map = m.from(2 + count * 4);
            let pair = |i: usize| Some((m.f2dot14(2 + i * 4)?, m.f2dot14(4 + i * 4)?));
            let mut last: Option<(f32, f32)> = None;
            for i in 0..count {
                let Some(next) = pair(i) else { break };
                if at <= next.0 {
                    at = match last {
                        Some(l) if next.0 > l.0 => l.1 + (next.1 - l.1) * (at - l.0) / (next.0 - l.0),
                        _ => next.1,
                    };
                    break;
                }
                last = Some(next);
            }
        }
        // Places have 14 bits after the point.
        let bits = at.clamp(-1.0, 1.0) * 16384.0;
        (if bits < 0.0 { bits - 0.5 } else { bits + 0.5 }) as i32 as f32 / 16384.0
    }).collect()
}

/// How much of a region's change holds at `at`, from where it begins on an axis, has its peak, and ends.
pub(crate) fn share(at: f32, start: f32, peak: f32, end: f32) -> f32 {
    if peak == 0.0 || at == peak || start > peak || peak > end || (start < 0.0 && end > 0.0) {
        1.0
    } else if at <= start || at >= end {
        0.0
    } else if at < peak {
        (at - start) / (peak - start)
    } else {
        (end - at) / (end - peak)
    }
}

/// The change that an item variation store has for an item.
pub(crate) fn delta(store: Data, outer: u16, inner: u16, place: &[f32]) -> Option<f32> {
    if place.is_empty() || (outer, inner) == (0xffff, 0xffff) {
        return None;
    }
    let regions = store.link32(2)?;
    if outer >= store.u16(6)? {
        return None;
    }
    let data = store.link32(8 + usize::from(outer) * 4)?;
    let (items, words, count) = (data.u16(0)?, data.u16(2)?, usize::from(data.u16(4)?));
    if inner >= items || count > REGIONS {
        return None;
    }
    let (long, words) = (words & 0x8000 != 0, usize::from(words & 0x7fff).min(count));
    let (wide, narrow) = if long { (4, 2) } else { (2, 1) };
    let row = data.from(6 + count * 2 + usize::from(inner) * (words * wide + (count - words) * narrow))?;
    let axes = usize::from(regions.u16(0)?);
    let mut sum = 0.0;
    for i in 0..count {
        let change = match (i < words, long) {
            (true, true) => row.i32(i * 4)? as f32,
            (true, false) => row.i16(i * 2)?.into(),
            (false, true) => row.i16(words * 4 + (i - words) * 2)?.into(),
            (false, false) => row.i8(words * 2 + i - words)?.into(),
        };
        if change != 0.0 {
            sum += change * region(regions, axes, data.u16(6 + i * 2)?, place)?;
        }
    }
    Some(sum)
}
/// How much of region `index` of a list of regions holds.
pub(crate) fn region(regions: Data, axes: usize, index: u16, place: &[f32]) -> Option<f32> {
    if axes > AXES {
        return None;
    }
    let r = regions.from(4 + usize::from(index) * axes * 6)?;
    let mut by = 1.0;
    for a in 0..axes {
        let at = place.get(a).copied().unwrap_or(0.0);
        by *= share(at, r.f2dot14(a * 6)?, r.f2dot14(a * 6 + 2)?, r.f2dot14(a * 6 + 4)?);
        if by == 0.0 {
            break;
        }
    }
    Some(by)
}
/// The same by way of a map from items to deltas, as `HVAR` and `COLR` have one.
pub(crate) fn mapped(map: Option<Data>, item: u32) -> Option<(u16, u16)> {
    let Some(map) = map else { return Some(((item >> 16) as u16, item as u16)) };
    let (format, entry) = (map.u8(0)?, map.u8(1)?);
    let (count, head) = if format == 0 { (u32::from(map.u16(2)?), 4) } else { (map.u32(2)?, 6) };
    let (size, bits) = (usize::from(entry >> 4 & 3) + 1, (entry & 15) + 1);
    let at = head + item.min(count.checked_sub(1)?) as usize * size;
    let mut v = 0u32;
    for i in 0..size {
        v = v << 8 | u32::from(map.u8(at + i)?);
    }
    Some(((v >> bits) as u16, (v & ((1 << bits) - 1)) as u16))
}

/// Numbers of points, packed in runs. `None` inside is for all of them.
fn points(data: Data, at: &mut usize) -> Option<Option<Vec<u16>>> {
    let mut count = usize::from(data.u8(*at)?);
    *at += 1;
    if count == 0 {
        return Some(None);
    }
    if count & 0x80 != 0 {
        count = (count & 0x7f) << 8 | usize::from(data.u8(*at)?);
        *at += 1;
    }
    let (mut all, mut last) = (Vec::new(), 0u16);
    while all.len() < count {
        let control = data.u8(*at)?;
        *at += 1;
        for _ in 0..=control & 0x7f {
            if all.len() == count {
                break;
            }
            last = if control & 0x80 != 0 {
                *at += 2;
                last.wrapping_add(data.u16(*at - 2)?)
            } else {
                *at += 1;
                last.wrapping_add(data.u8(*at - 1)?.into())
            };
            all.push(last);
        }
    }
    Some(Some(all))
}
fn deltas(data: Data, at: &mut usize, count: usize) -> Option<Vec<f32>> {
    let mut all = Vec::new();
    while all.len() < count {
        let control = data.u8(*at)?;
        *at += 1;
        for _ in 0..=control & 0x3f {
            if all.len() == count {
                break;
            }
            all.push(match control >> 6 {
                0 => { *at += 1; data.i8(*at - 1)?.into() }
                1 => { *at += 2; data.i16(*at - 2)?.into() }
                2 => 0.0,
                _ => { *at += 4; data.i32(*at - 4)? as f32 }
            });
        }
    }
    Some(all)
}

/// Move the points of a glyph by what `gvar` says of it at `place`. The last four are its phantom points. `ends` has
/// the last point of each contour, and is empty for a compound glyph, whose points are the places of its parts. `left`
/// is how many moves of points the glyph may still take.
pub(crate) fn outline(gvar: Data, glyph: u16, place: &[f32], all: &mut [[f32; 2]], ends: &[u16], left: &mut usize) -> Option<()> {
    let axes = usize::from(gvar.u16(4)?);
    let (shared, shared_count) = (gvar.link32(8), gvar.u16(6)?);
    if glyph >= gvar.u16(12)? || axes > AXES {
        return None;
    }
    let (long, base) = (gvar.u16(14)? & 1 != 0, gvar.u32(16)? as usize);
    let offset = |i: usize| if long { gvar.u32(20 + i * 4).map(|v| v as usize) } else { gvar.u16(20 + i * 2).map(|v| usize::from(v) * 2) };
    let (from, to) = (offset(glyph.into())?, offset(usize::from(glyph) + 1)?);
    if to <= from {
        return Some(());
    }
    let data = gvar.part(base.checked_add(from)?, to - from)?;
    let (head, mut at) = (data.u16(0)?, usize::from(data.u16(2)?));
    let same = if head & 0x8000 != 0 { points(data, &mut at)? } else { None };
    let (mut tuple, still) = (4, all.to_vec());
    for _ in 0..head & 0xfff {
        let (size, flags) = (usize::from(data.u16(tuple)?), data.u16(tuple + 2)?);
        tuple += 4;
        let peak = if flags & 0x8000 != 0 {
            tuple += axes * 2;
            data.from(tuple - axes * 2)?
        } else {
            if flags & 0xfff >= shared_count {
                return None;
            }
            shared?.from(usize::from(flags & 0xfff) * axes * 2)?
        };
        let between = flags & 0x4000 != 0;
        let (low, high) = (data.from(tuple), data.from(tuple + axes * 2));
        if between {
            tuple += axes * 4;
        }
        let mut by = 1.0;
        for a in 0..axes {
            let p = peak.f2dot14(a * 2)?;
            let (start, end) = if between { (low?.f2dot14(a * 2)?, high?.f2dot14(a * 2)?) } else { (p.min(0.0), p.max(0.0)) };
            let v = place.get(a).copied().unwrap_or(0.0);
            by *= share(v, start, p, end);
        }
        let mine = at;
        at = at.checked_add(size)?;
        if by == 0.0 {
            continue;
        }
        *left = left.checked_sub(all.len())?;
        let mut read = mine;
        let own = flags & 0x2000 != 0;
        let list = if own { points(data, &mut read)? } else { None };
        let list = if own { &list } else { &same };
        let count = list.as_ref().map_or(all.len(), Vec::len);
        let (x, y) = (deltas(data, &mut read, count)?, deltas(data, &mut read, count)?);
        match list {
            None => {
                for (p, (x, y)) in all.iter_mut().zip(x.iter().zip(&y)) {
                    *p = [p[0] + x * by, p[1] + y * by];
                }
            }
            Some(list) => {
                let mut moves: Vec<Option<[f32; 2]>> = alloc::vec![None; all.len()];
                for (i, (x, y)) in list.iter().zip(x.iter().zip(&y)) {
                    if let Some(m) = moves.get_mut(usize::from(*i)) {
                        let old = m.unwrap_or([0.0; 2]);
                        *m = Some([old[0] + x * by, old[1] + y * by]);
                    }
                }
                inferred(&still, &mut moves, ends);
                for (p, m) in all.iter_mut().zip(&moves) {
                    if let Some(m) = m {
                        *p = [p[0] + m[0], p[1] + m[1]];
                    }
                }
            }
        }
    }
    Some(())
}

/// Give a move to the points of a contour that have none, where others have: between the two nearest ones.
fn inferred(points: &[[f32; 2]], moves: &mut [Option<[f32; 2]>], ends: &[u16]) {
    let mut first = 0;
    for &end in ends {
        let end = usize::from(end) + 1;
        if end > points.len() || first >= end {
            return;
        }
        let known: Vec<usize> = (first..end).filter(|&i| moves[i].is_some()).collect();
        if !known.is_empty() && known.len() < end - first {
            for (k, &a) in known.iter().enumerate() {
                let b = known[(k + 1) % known.len()];
                let (from, to) = (moves[a].unwrap_or_default(), moves[b].unwrap_or_default());
                let mut i = if a + 1 == end { first } else { a + 1 };
                while i != b {
                    moves[i] = Some([0, 1].map(|d| {
                        let (p, q, v) = (points[a][d], points[b][d], points[i][d]);
                        if p == q {
                            if from[d] == to[d] { from[d] } else { 0.0 }
                        } else {
                            let (low, high) = if p < q { ((p, from[d]), (q, to[d])) } else { ((q, to[d]), (p, from[d])) };
                            if v <= low.0 { low.1 } else if v >= high.0 { high.1 } else { low.1 + (high.1 - low.1) * (v - low.0) / (high.0 - low.0) }
                        }
                    }));
                    i = if i + 1 == end { first } else { i + 1 };
                }
            }
        }
        first = end;
    }
}
