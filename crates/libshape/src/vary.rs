//! Variable fonts: where a font is between its designs, and what that changes (OpenType's `fvar`, `avar`, the item
//! variation store, and the tuples of `gvar`).

use alloc::vec::Vec;

use crate::data::{Data, Num};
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

pub(crate) fn axes(fvar: Data) -> Vec<Axis> {
    let read = || {
        let (at, count, size) = (fvar.n16(4)?, fvar.n16(8)?, fvar.n16(10)?);
        let mut all = Vec::new();
        for i in fvar.budget().count(count.min(AXES)) {
            let a = fvar.from(at + i * size)?;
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
    axes.iter().map(|axis| { // AXES at most
        let v = wanted.iter().rev().find(|w| w.0 == axis.tag && w.1.is_finite()).map_or(axis.normal, |w| w.1.clamp(axis.least, axis.most)); // paid by the caller's list
        let mut at = if v < axis.normal { (v - axis.normal) / (axis.normal - axis.least) } else if v > axis.normal { (v - axis.normal) / (axis.most - axis.normal) } else { 0.0 };
        // The map of this axis: pairs of a place and what it becomes, with lines between.
        if let Some(m) = map {
            let count = m.n16(0).unwrap_or_default();
            map = m.from(2 + count * 4);
            let pair = |i: Num| Some((m.f2dot14(2 + i * 4)?, m.f2dot14(4 + i * 4)?));
            let mut last: Option<(f32, f32)> = None;
            for i in m.budget().count(count) {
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
    let data = store.link32(Num::from(outer) * 4 + 8)?;
    let (items, words, count) = (data.u16(0)?, data.u16(2)?, data.n16(4)?);
    if inner >= items || count > REGIONS {
        return None;
    }
    let (long, words) = (words & 0x8000 != 0, Num::from(words & 0x7fff).min(count));
    let (wide, narrow) = if long { (4, 2) } else { (2, 1) };
    let row = data.from(6 + count * 2 + (words * wide + (count - words) * narrow) * inner)?;
    let axes = regions.n16(0)?;
    let mut sum = 0.0;
    for i in store.budget().count(count) {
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
pub(crate) fn region(regions: Data, axes: Num, index: u16, place: &[f32]) -> Option<f32> {
    if axes > AXES {
        return None;
    }
    let r = regions.from(4 + axes * index * 6)?;
    let mut by = 1.0;
    for a in regions.budget().count(axes) {
        let at = place.get(a.at()).copied().unwrap_or(0.0);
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
    let (count, head) = if format == 0 { (map.n16(2)?, 4) } else { (map.n32(2)?, 6) };
    let (size, bits) = (Num::from(entry >> 4 & 3) + 1, (entry & 15) + 1);
    let at = head + count.checked_sub(1)?.min(item) * size;
    let mut v = 0u32;
    for i in map.budget().count(size) {
        v = v << 8 | u32::from(map.u8(at + i)?);
    }
    Some(((v >> bits) as u16, (v & ((1 << bits) - 1)) as u16))
}

/// Numbers of points, packed in runs. `None` inside is for all of them.
fn points(data: Data, at: &mut Num) -> Option<Option<Vec<u16>>> {
    let first = data.n8(*at)?;
    *at = *at + 1;
    if first == 0 {
        return Some(None);
    }
    let mut count = first.at();
    if count & 0x80 != 0 {
        count = (count & 0x7f) << 8 | data.n8(*at)?.at();
        *at = *at + 1;
    }
    let (mut all, mut last) = (Vec::new(), 0u16);
    while all.len() < count { // reads
        let control = data.u8(*at)?;
        *at = *at + 1;
        for _ in data.budget().count(control & 0x7f).chain([Num::default()]) {
            if all.len() == count {
                break;
            }
            let (step, size) = if control & 0x80 != 0 { (data.u16(*at)?, 2) } else { (data.u8(*at)?.into(), 1) };
            *at = *at + size;
            last = last.wrapping_add(step);
            all.push(last);
        }
    }
    Some(Some(all))
}
fn deltas(data: Data, at: &mut Num, count: usize) -> Option<Vec<f32>> {
    let mut all = Vec::new();
    while all.len() < count { // reads
        let control = data.u8(*at)?;
        *at = *at + 1;
        for _ in data.budget().count(control & 0x3f).chain([Num::default()]) {
            if all.len() == count {
                break;
            }
            let (change, size) = match control >> 6 {
                0 => (data.i8(*at)?.into(), 1),
                1 => (data.i16(*at)?.into(), 2),
                2 => (0.0, 0),
                _ => (data.i32(*at)? as f32, 4),
            };
            *at = *at + size;
            all.push(change);
        }
    }
    Some(all)
}

/// Move the points of a glyph by what `gvar` says of it at `place`. The last four are its phantom points. `ends` has
/// the last point of each contour, and is empty for a compound glyph, whose points are the places of its parts.
pub(crate) fn outline(gvar: Data, glyph: u16, place: &[f32], all: &mut [[f32; 2]], ends: &[u16]) -> Option<()> {
    let budget = gvar.budget();
    let axes = gvar.n16(4)?;
    let (shared, shared_count) = (gvar.link32(8), gvar.u16(6)?);
    if glyph >= gvar.u16(12)? || axes > AXES {
        return None;
    }
    let (long, base) = (gvar.u16(14)? & 1 != 0, gvar.n32(16)?);
    let offset = |i: Num| if long { gvar.n32(20 + i * 4) } else { gvar.n16(20 + i * 2).map(|v| v * 2) };
    let (from, to) = (offset(glyph.into())?, offset(Num::from(glyph) + 1)?);
    if to <= from {
        return Some(());
    }
    let data = gvar.part(base + from, to - from)?;
    let (head, mut at) = (data.u16(0)?, data.n16(2)?);
    let same = if head & 0x8000 != 0 { points(data, &mut at)? } else { None };
    budget.spend(all.len())?;
    let (mut tuple, still) = (Num::from(4), all.to_vec());
    for _ in budget.count(head & 0xfff) {
        let (size, flags) = (data.n16(tuple)?, data.u16(tuple + 2)?);
        tuple = tuple + 4;
        let peak = if flags & 0x8000 != 0 {
            let own = data.from(tuple)?;
            tuple = tuple + axes * 2;
            own
        } else {
            if flags & 0xfff >= shared_count {
                return None;
            }
            shared?.from(axes * (flags & 0xfff) * 2)?
        };
        let between = flags & 0x4000 != 0;
        let (low, high) = (data.from(tuple), data.from(tuple + axes * 2));
        if between {
            tuple = tuple + axes * 4;
        }
        let mut by = 1.0;
        for a in budget.count(axes) {
            let p = peak.f2dot14(a * 2)?;
            let (start, end) = if between { (low?.f2dot14(a * 2)?, high?.f2dot14(a * 2)?) } else { (p.min(0.0), p.max(0.0)) };
            let v = place.get(a.at()).copied().unwrap_or(0.0);
            by *= share(v, start, p, end);
        }
        let mut read = at;
        at = at + size;
        if by == 0.0 {
            continue;
        }
        let own = flags & 0x2000 != 0;
        let list = if own { points(data, &mut read)? } else { None };
        let list = if own { &list } else { &same };
        let count = list.as_ref().map_or(all.len(), Vec::len);
        // The moves of this tuple, and what follows from them for the other points.
        budget.spend(count + 3 * all.len())?;
        let (x, y) = (deltas(data, &mut read, count)?, deltas(data, &mut read, count)?);
        match list {
            None => {
                for (p, (x, y)) in all.iter_mut().zip(x.iter().zip(&y)) { // paid above
                    *p = [p[0] + x * by, p[1] + y * by];
                }
            }
            Some(list) => {
                let mut moves: Vec<Option<[f32; 2]>> = alloc::vec![None; all.len()];
                for (i, (x, y)) in list.iter().zip(x.iter().zip(&y)) { // paid above
                    if let Some(m) = moves.get_mut(usize::from(*i)) {
                        let old = m.unwrap_or([0.0; 2]);
                        *m = Some([old[0] + x * by, old[1] + y * by]);
                    }
                }
                inferred(&still, &mut moves, ends);
                for (p, m) in all.iter_mut().zip(&moves) { // paid above
                    if let Some(m) = m {
                        *p = [p[0] + m[0], p[1] + m[1]];
                    }
                }
            }
        }
    }
    Some(())
}

/// Give a move to the points of a contour that have none, where others have: between the two nearest ones. Each point is
/// looked at three times at most.
fn inferred(points: &[[f32; 2]], moves: &mut [Option<[f32; 2]>], ends: &[u16]) {
    let mut first = 0;
    for &end in ends { // paid by the caller
        let end = usize::from(end) + 1;
        if end > points.len() || first >= end {
            return;
        }
        let known: Vec<usize> = (first..end).filter(|&i| moves[i].is_some()).collect();
        if !known.is_empty() && known.len() < end - first {
            for (k, &a) in known.iter().enumerate() { // paid by the caller
                let b = known[(k + 1) % known.len()];
                let (from, to) = (moves[a].unwrap_or_default(), moves[b].unwrap_or_default());
                let mut i = if a + 1 == end { first } else { a + 1 };
                while i != b { // paid by the caller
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
