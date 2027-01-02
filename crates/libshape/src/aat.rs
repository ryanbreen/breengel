//! Apple's layout tables, for fonts that have no rules of OpenType: `morx` changes glyphs, and `kerx` and `kern` place them.
//! They are as Apple's TrueType Reference Manual has them: most are state machines that read the glyphs one by one.

use alloc::vec::Vec;

use crate::data::{search, Data};
use crate::face::Face;
use crate::layout::{self, class, flag, Item, Kinds, Place};
use crate::shape::Feature;
use crate::{glyf, vary, Tag};

/// A glyph that is gone, and that the machines still see.
const DELETED: u16 = 0xffff;

/// What is found for a glyph in a lookup table, whose values have `size` bytes.
fn lookup(t: Data, glyph: u16, size: usize) -> Option<u32> {
    let read = |d: Data, at: usize| if size == 4 { d.u32(at) } else { d.u16(at).map(u32::from) };
    let g = usize::from(glyph);
    match t.u16(0)? {
        0 => read(t, 2 + g * size),
        format @ (2 | 4 | 6) => {
            let (unit, count) = (usize::from(t.u16(2)?), usize::from(t.u16(4)?));
            let head = if format == 6 { 2 } else { 4 };
            if unit < head + if format == 4 { 2 } else { size } { return None; }
            let at = search(count, |i| {
                let (last, first) = (t.u16(12 + i * unit)?, t.u16(12 + i * unit + head - 2)?);
                Some(if last < glyph { core::cmp::Ordering::Less } else if first > glyph { core::cmp::Ordering::Greater } else { core::cmp::Ordering::Equal })
            })?;
            let entry = 12 + at * unit;
            if format != 4 { return read(t, entry + head); }
            read(t, usize::from(t.u16(entry + 4)?) + usize::from(glyph - t.u16(entry + 2)?) * size)
        }
        8 => {
            let i = g.checked_sub(t.u16(2)?.into()).filter(|&i| i < usize::from(t.u16(4).unwrap_or(0)))?;
            t.u16(6 + i * 2).map(u32::from)
        }
        10 => {
            let (unit, first, count) = (t.u16(2)?, usize::from(t.u16(4)?), usize::from(t.u16(6)?));
            let i = g.checked_sub(first).filter(|&i| i < count)?;
            match unit {
                1 => t.u8(8 + i).map(u32::from),
                2 => t.u16(8 + i * 2).map(u32::from),
                4 => t.u32(8 + i * 4),
                _ => None,
            }
        }
        _ => None,
    }
}

/// A machine that is at one state, and goes to another by the class of each glyph.
struct Machine<'a> {
    classes: Data<'a>,
    states: Data<'a>,
    entries: Data<'a>,
    count: usize,
    /// The bytes of one entry.
    size: usize,
    /// The older form, with numbers of fewer bits.
    old: bool,
    /// Where the states begin, which the older form counts in its own way.
    base: usize,
}
#[derive(Clone, Copy)]
struct Entry<'a> {
    state: usize,
    flags: u16,
    rest: Data<'a>,
}
impl<'a> Machine<'a> {
    fn new(d: Data<'a>, words: usize) -> Option<Self> {
        let at = |i: usize| d.from(d.u32(i)? as usize);
        let base = d.u32(8)? as usize;
        Some(Self { classes: at(4)?, states: at(8)?, entries: at(12)?, count: (d.u32(0)? as usize).min(1 << 16), size: 4 + words * 2, old: false, base })
    }
    fn older(d: Data<'a>) -> Option<Self> {
        let at = |i: usize| d.from(d.u16(i)?.into());
        Some(Self { classes: at(2)?, states: at(4)?, entries: at(6)?, count: d.u16(0)?.into(), size: 4, old: true, base: d.u16(4)?.into() })
    }
    fn class(&self, glyph: u16) -> usize {
        if glyph == DELETED { return 2; }
        let class = if self.old {
            let i = glyph.checked_sub(self.classes.u16(0).unwrap_or(0)).filter(|&i| i < self.classes.u16(2).unwrap_or(0));
            i.and_then(|i| self.classes.u8(4 + usize::from(i))).map(usize::from)
        } else {
            lookup(self.classes, glyph, 2).map(|c| c as usize)
        };
        class.filter(|&c| c < self.count).unwrap_or(1)
    }
    fn entry(&self, state: usize, class: usize) -> Option<Entry<'a>> {
        let cell = state.checked_mul(self.count)?.checked_add(class)?;
        let index = if self.old { self.states.u8(cell)?.into() } else { usize::from(self.states.u16(cell.checked_mul(2)?)?) };
        let e = self.entries.part(index * self.size, self.size)?;
        let next = usize::from(e.u16(0)?);
        let state = if self.old { next.checked_sub(self.base)? / self.count.max(1) } else { next };
        Some(Entry { state, flags: e.u16(2)?, rest: e.from(4)? })
    }
    /// Read `items` to the end, and the end itself. `act` does what an entry asks at a place, and says where that place is now.
    fn run(&self, items: &mut Vec<Item>, mut act: impl FnMut(&mut Vec<Item>, usize, &Entry) -> Option<usize>) -> Option<()> {
        let (mut state, mut i) = (0, 0);
        // A machine may stay where it is, but not for ever.
        let mut left = items.len() * 16 + 256;
        loop {
            left = left.checked_sub(1)?;
            let class = items.get(i).map_or(0, |it| self.class(it.glyph));
            let e = self.entry(state, class)?;
            let end = i >= items.len();
            i = act(items, i, &e)?;
            state = e.state;
            if end { return Some(()); }
            if e.flags & 0x4000 == 0 { i += 1; }
        }
    }
}

/// The parts of `morx` that are on for what the caller wants.
pub(crate) struct Plan {
    /// Where each begins in the table, its coverage, and its kind.
    parts: Vec<(usize, u32)>,
    kern: bool,
    /// How much of each of the font's regions of variation is in this face.
    shares: Vec<f32>,
}

impl Plan {
    pub fn new(face: &Face, features: &[Feature]) -> Self {
        let mut made = Self { parts: Vec::new(), kern: !features.iter().any(|f| f.tag == *b"kern" && f.value == 0), shares: shares(face).unwrap_or_default() };
        let asked: Vec<(u16, u16)> = features.iter().flat_map(|f| settings(&f.tag, f.value)).collect();
        let _ = made.read(face.table(b"morx"), &asked);
        made
    }
    fn read(&mut self, t: Data, asked: &[(u16, u16)]) -> Option<()> {
        let mut at = 8;
        for _ in 0..t.u32(4)?.min(256) {
            let chain = t.from(at)?;
            let mut flags = chain.u32(0)?;
            let (features, count) = (chain.u32(8)? as usize, chain.u32(12)?);
            for i in 0..features.min(4096) {
                let f = chain.part(16 + i * 12, 12)?;
                if asked.contains(&(f.u16(0)?, f.u16(2)?)) { flags = flags & f.u32(8)? | f.u32(4)?; }
            }
            let mut sub = 16 + features.checked_mul(12)?;
            for _ in 0..count.min(4096) {
                let s = chain.from(sub)?;
                let (size, coverage) = (s.u32(0)? as usize, s.u32(4)?);
                // Those for lines that run down are left out.
                if s.u32(8)? & flags != 0 && (coverage & 0x8000_0000 == 0 || coverage & 0x2000_0000 != 0) { self.parts.push((at + sub, coverage)); }
                sub = sub.checked_add(size.max(12))?;
            }
            at = at.checked_add((chain.u32(4)? as usize).max(16))?;
        }
        Some(())
    }

    pub fn substitute(&self, face: &Face, kinds: &Kinds, items: &mut Vec<Item>, backward: bool) {
        let t = face.table(b"morx");
        let most = items.len() * 8 + 256;
        for &(at, coverage) in &self.parts {
            let Some(body) = t.part(at, t.u32(at).unwrap_or(0) as usize).or_else(|| t.from(at)).and_then(|s| s.from(12)) else { continue };
            // The glyphs are in the order of the text here, and a table may want them from the left, or from the end.
            let turned = if coverage & 0x1000_0000 != 0 { coverage & 0x4000_0000 != 0 } else { (coverage & 0x4000_0000 != 0) != backward };
            if turned { items.reverse(); }
            let _ = match coverage & 0xff {
                0 => rearrange(body, items),
                1 => contextual(body, items),
                2 => ligatures(body, items),
                4 => single(body, items),
                5 => insert(body, items, most),
                _ => None,
            };
            if turned { items.reverse(); }
        }
        items.retain(|it| it.glyph != DELETED);
        for it in items.iter_mut() {
            if it.flags & flag::SUBSTITUTED != 0 { it.flags &= !flag::HIDDEN; }
            kinds.settle(it, it.class);
        }
        // What is drawn first must not stand for later text than what follows it.
        let mut low = u32::MAX;
        for it in items.iter_mut().rev() {
            low = low.min(it.cluster);
            it.cluster = low;
        }
    }

    pub fn position(&self, face: &Face, items: &[Item], places: &mut [Place], backward: bool) {
        if !self.kern { return; }
        let mut order: Vec<usize> = (0..items.len()).filter(|&i| seen(&items[i])).collect();
        if backward { order.reverse(); }
        let mut line = Line { face, items, places, order, shares: &self.shares };
        let _ = if face.has(b"kerx") { line.kerx(face.table(b"kerx")) } else { line.kern(face.table(b"kern")) };
    }
}

/// Kerning alone, for a font that has a table of it and no rules of OpenType for it. Marks are passed over.
pub(crate) fn kern(face: &Face, items: &[Item], places: &mut [Place], backward: bool) {
    let mut order: Vec<usize> = (0..items.len()).filter(|&i| seen(&items[i]) && items[i].class != class::MARK).collect();
    if backward { order.reverse(); }
    let shares = shares(face).unwrap_or_default();
    let mut line = Line { face, items, places, order, shares: &shares };
    let _ = if face.has(b"kerx") { line.kerx(face.table(b"kerx")) } else { line.kern(face.table(b"kern")) };
}

/// Apple's settings for a feature of OpenType, as its registry of features has them.
fn settings(tag: &Tag, value: u16) -> Vec<(u16, u16)> {
    let on = value != 0;
    let pick = |kind: u16, yes: u16, no: u16| alloc::vec![(kind, if on { yes } else { no })];
    match tag {
        b"liga" => pick(1, 2, 3),
        b"clig" => pick(1, 18, 19),
        b"dlig" => pick(1, 4, 5),
        b"hlig" => pick(1, 20, 21),
        b"calt" => pick(36, 0, 1),
        b"swsh" => pick(36, 2, 3),
        b"cswh" => pick(36, 4, 5),
        b"smcp" => alloc::vec![(37, u16::from(on)), (3, if on { 3 } else { 0 })],
        b"pcap" => pick(37, 2, 0),
        b"c2sc" => pick(38, 1, 0),
        b"c2pc" => pick(38, 2, 0),
        b"tnum" if on => alloc::vec![(6, 0)],
        b"pnum" if on => alloc::vec![(6, 1)],
        b"onum" if on => alloc::vec![(21, 0)],
        b"lnum" if on => alloc::vec![(21, 1)],
        b"sups" => pick(10, 1, 0),
        b"subs" => pick(10, 2, 0),
        b"ordn" => pick(10, 3, 0),
        b"sinf" => pick(10, 4, 0),
        b"afrc" => pick(11, 1, 0),
        b"frac" => pick(11, 2, 0),
        b"zero" => pick(14, 4, 5),
        [b's', b's', a @ b'0'..=b'2', b @ b'0'..=b'9'] => {
            let n = u16::from(a - b'0') * 10 + u16::from(b - b'0');
            pick(35, n * 2, n * 2 + 1)
        }
        _ => Vec::new(),
    }
}

/// A non-joiner is between the glyphs beside it, though it is not drawn.
fn seen(it: &Item) -> bool {
    it.flags & (flag::HIDDEN | flag::NON_JOINER) != flag::HIDDEN
}
fn put(it: &mut Item, glyph: u16) {
    it.glyph = glyph;
    it.flags |= flag::SUBSTITUTED;
}
/// Glyphs that are moved or joined stand for the same text.
fn share(items: &mut [Item]) {
    let low = items.iter().map(|it| it.cluster).min().unwrap_or(0);
    for it in items { it.cluster = low; }
}

fn rearrange(d: Data, items: &mut Vec<Item>) -> Option<()> {
    /// How many are taken from the front and from the end for each verb, and which of the two pairs is turned around.
    const VERBS: [(usize, usize, bool, bool); 16] = [
        (0, 0, false, false), (1, 0, false, false), (0, 1, false, false), (1, 1, false, false), (2, 0, false, false), (2, 0, true, false), (0, 2, false, false), (0, 2, false, true),
        (1, 2, false, false), (1, 2, false, true), (2, 1, false, false), (2, 1, true, false), (2, 2, false, false), (2, 2, true, false), (2, 2, false, true), (2, 2, true, true),
    ];
    let (mut first, mut last) = (None, None);
    Machine::new(d, 0)?.run(items, |items, i, e| {
        let here = (i < items.len()).then_some(i);
        if e.flags & 0x8000 != 0 { first = here; }
        if e.flags & 0x2000 != 0 { last = here; }
        let (front, back, turn_front, turn_back) = VERBS[usize::from(e.flags & 15)];
        if let (Some(a), Some(b), true) = (first, last, front + back > 0) {
            if a <= b && b < items.len() && b - a + 1 >= front + back {
                let part = &mut items[a..=b];
                let n = part.len();
                let (head, tail): (Vec<Item>, Vec<Item>) = (part[..front].to_vec(), part[n - back..].to_vec());
                part.copy_within(front..n - back, back);
                let (left, right) = (&mut part[..back], tail);
                left.copy_from_slice(&right);
                if turn_back { left.reverse(); }
                let right = &mut part[n - front..];
                right.copy_from_slice(&head);
                if turn_front { right.reverse(); }
                share(part);
            }
        }
        Some(i)
    })
}

fn contextual(d: Data, items: &mut Vec<Item>) -> Option<()> {
    let tables = d.from(d.u32(16)? as usize)?;
    let change = |index: u16, glyph: u16| -> Option<u16> {
        if index == 0xffff || glyph == DELETED { return None; }
        lookup(tables.from(tables.u32(usize::from(index) * 4)? as usize)?, glyph, 2).filter(|&g| g != 0).map(|g| g as u16)
    };
    let mut mark = None::<usize>;
    Machine::new(d, 2)?.run(items, |items, i, e| {
        if let Some(it) = mark.and_then(|m| items.get_mut(m)) {
            if let Some(g) = change(e.rest.u16(0)?, it.glyph) { put(it, g); }
        }
        if let Some(it) = items.get_mut(i) {
            if let Some(g) = change(e.rest.u16(2)?, it.glyph) { put(it, g); }
        }
        if e.flags & 0x8000 != 0 { mark = Some(i); }
        Some(i)
    })
}

fn ligatures(d: Data, items: &mut Vec<Item>) -> Option<()> {
    let at = |i: usize| d.from(d.u32(i)? as usize);
    let (actions, components, made) = (at(16)?, at(20)?, at(24)?);
    let mut stack: Vec<usize> = Vec::new();
    Machine::new(d, 1)?.run(items, |items, i, e| {
        if e.flags & 0x8000 != 0 && i < items.len() && stack.last() != Some(&i) {
            if stack.len() == 64 { stack.remove(0); }
            stack.push(i);
        }
        if e.flags & 0x2000 != 0 {
            let (mut action, mut sum) = (usize::from(e.rest.u16(0)?), 0i64);
            let mut gone: Vec<usize> = Vec::new();
            let mut formed: Vec<usize> = Vec::new();
            while let Some(place) = stack.pop() {
                let Some(a) = actions.u32(action * 4) else { break };
                action += 1;
                let offset = i64::from((a << 2) as i32 >> 2);
                let index = i64::from(items[place].glyph) + offset;
                let Some(part) = usize::try_from(index * 2).ok().and_then(|i| components.u16(i)) else { break };
                sum += i64::from(part);
                if a & 0xc000_0000 != 0 {
                    let Some(glyph) = usize::try_from(sum * 2).ok().and_then(|i| made.u16(i)) else { break };
                    let low = gone.iter().chain([&place]).map(|&g| items[g].cluster).min().unwrap_or(0);
                    put(&mut items[place], glyph);
                    items[place].cluster = low;
                    for g in gone.drain(..) { items[g].glyph = DELETED; }
                    formed.push(place);
                    sum = 0;
                } else {
                    gone.push(place);
                }
                if a & 0x8000_0000 != 0 { break; }
            }
            // A ligature may be a part of the next one.
            stack.extend(formed.into_iter().rev());
        }
        Some(i)
    })
}

fn single(d: Data, items: &mut [Item]) -> Option<()> {
    for it in items.iter_mut().filter(|it| it.glyph != DELETED) {
        if let Some(g) = lookup(d, it.glyph, 2).filter(|&g| g != 0) { put(it, g as u16); }
    }
    Some(())
}

fn insert(d: Data, items: &mut Vec<Item>, most: usize) -> Option<()> {
    let glyphs = d.from(d.u32(16)? as usize)?;
    let mut mark = None::<usize>;
    Machine::new(d, 2)?.run(items, |items, i, e| {
        let mut i = i;
        let add = |items: &mut Vec<Item>, at: usize, before: bool, index: u16, count: usize| -> usize {
            if index == 0xffff || count == 0 || items.is_empty() || items.len() + count > most { return 0; }
            let like = items[at.min(items.len() - 1)];
            let to = if before { at } else { at + 1 }.min(items.len());
            let new: Vec<Item> = (0..count).filter_map(|k| glyphs.u16((usize::from(index) + k) * 2)).map(|glyph| Item { glyph, flags: flag::SUBSTITUTED, class: class::BASE, ..like }).collect();
            let n = new.len();
            items.splice(to..to, new);
            n
        };
        let (current, marked) = (e.rest.u16(0)?, e.rest.u16(2)?);
        if let Some(m) = mark {
            let n = add(items, m, e.flags & 0x400 != 0, marked, (e.flags & 31).into());
            i += n;
        }
        // The mark is set before the glyphs are put in, so that it is on the glyph that was read.
        let was = i;
        let before = e.flags & 0x800 != 0;
        let n = add(items, i, before, current, (e.flags >> 5 & 31).into());
        if e.flags & 0x8000 != 0 { mark = Some(was + if before { n } else { 0 }); }
        if e.flags & 0x4000 == 0 { i += n; }
        Some(i)
    })
}

// ---- places ----------------------------------------------------------------------------------------

/// How much of each shared region of `gvar` is in the face.
fn shares(face: &Face) -> Option<Vec<f32>> {
    let gvar = face.table(b"gvar");
    let (axes, count) = (usize::from(gvar.u16(4)?), usize::from(gvar.u16(6)?));
    let peaks = gvar.link32(8)?;
    Some((0..count).map(|i| {
        (0..axes).map(|a| {
            let (at, peak) = (face.place().get(a).copied().unwrap_or(0.0), peaks.f2dot14((i * axes + a) * 2).unwrap_or(0.0));
            vary::share(at, peak.min(0.0), peak, peak.max(0.0))
        }).product()
    }).collect())
}

struct Line<'a> {
    face: &'a Face,
    items: &'a [Item],
    places: &'a mut [Place],
    /// The glyphs that are seen, from the left.
    order: Vec<usize>,
    shares: &'a [f32],
}
impl Line<'_> {
    fn glyph(&self, k: usize) -> u16 {
        self.items[self.order[k]].glyph
    }
    fn pairs(&mut self, value: impl Fn(u16, u16) -> Option<f32>) {
        for k in 1..self.order.len() {
            if let Some(v) = value(self.glyph(k - 1), self.glyph(k)) { self.places[self.order[k - 1]].advance += v; }
        }
    }
    fn kerx(&mut self, t: Data) -> Option<()> {
        let mut at = 8;
        for _ in 0..t.u32(4)?.min(4096) {
            let s = t.from(at)?;
            let (size, coverage, tuples) = (s.u32(0)? as usize, s.u32(4)?, if t.u16(0)? >= 4 { s.u32(8)? } else { 0 });
            if coverage & 0xa000_0000 == 0 {
                let (cross, turned) = (coverage & 0x4000_0000 != 0, coverage & 0x1000_0000 != 0);
                let _ = match coverage & 0xff {
                    0 if !cross => self.list(s, tuples),
                    1 => self.contextual(s, turned, cross, tuples),
                    2 if !cross => self.grid(s),
                    4 => self.anchors(s, turned),
                    6 if !cross => self.indexed(s, tuples),
                    _ => None,
                };
            }
            at = at.checked_add(size.max(12))?;
        }
        Some(())
    }
    /// A value, or where the table varies the default and what each region adds to it.
    fn value(s: Data, raw: u32, long: bool, tuples: u32, shares: &[f32], base: usize) -> Option<f32> {
        if tuples == 0 { return Some(if long { raw as i32 as f32 } else { f32::from(raw as u16 as i16) }); }
        let v = s.from(base.checked_add(raw as usize)?)?;
        let more: f32 = (1..(tuples as usize).min(shares.len() + 1)).map(|i| v.i16(i * 2).map_or(0.0, f32::from) * shares[i - 1]).sum();
        Some(f32::from(v.i16(0)?) + more)
    }
    fn list(&mut self, s: Data, tuples: u32) -> Option<()> {
        let count = s.u32(12)? as usize;
        let shares = self.shares;
        self.pairs(|a, b| {
            let key = u32::from(a) << 16 | u32::from(b);
            let i = search(count, |i| Some(s.u32(28 + i * 6)?.cmp(&key)))?;
            Self::value(s, s.u16(32 + i * 6)?.into(), false, tuples, shares, 0)
        });
        Some(())
    }
    fn grid(&mut self, s: Data) -> Option<()> {
        let (left, right, array) = (s.from(s.u32(16)? as usize)?, s.from(s.u32(20)? as usize)?, s.u32(24)? as usize);
        self.pairs(|a, b| {
            let (l, r) = (lookup(left, a, 2)? as usize, lookup(right, b, 2)? as usize);
            // The rows are counted from the array, or from the table with the array's place in it.
            let at = if l >= array { l } else { array + l };
            s.i16(at + r).map(f32::from)
        });
        Some(())
    }
    fn indexed(&mut self, s: Data, tuples: u32) -> Option<()> {
        let long = s.u32(12)? & 1 != 0;
        let at = |i: usize| s.u32(i).map(|v| v as usize);
        let (rows, columns, array) = (s.from(at(20)?)?, s.from(at(24)?)?, s.from(at(28)?)?);
        let vectors = if tuples > 0 { at(32)? } else { 0 };
        let (size, shares) = (if long { 4 } else { 2 }, self.shares);
        self.pairs(|a, b| {
            let i = (lookup(rows, a, size).unwrap_or(0) as usize).checked_add(lookup(columns, b, size).unwrap_or(0) as usize)?;
            let at = i.checked_mul(size)?;
            let raw = if long { array.u32(at)? } else { array.u16(at)?.into() };
            Self::value(s, raw, long, tuples, shares, vectors)
        });
        Some(())
    }
    /// Let a machine read the glyphs as they are, in the order of the line or against it. `act` is told the place in `order`.
    fn walk(&mut self, machine: &Machine, turned: bool, mut act: impl FnMut(&mut Self, Option<usize>, &Entry) -> Option<()>) -> Option<()> {
        let mut read: Vec<Item> = self.order.iter().map(|&i| self.items[i]).collect();
        let n = read.len();
        if turned { read.reverse(); }
        machine.run(&mut read, |_, i, e| {
            act(self, (i < n).then(|| if turned { n - 1 - i } else { i }), e)?;
            Some(i)
        })
    }
    /// Move a glyph, and all that is on its right with it, or only up.
    fn shift(&mut self, k: usize, by: f32, cross: bool, turned: bool) {
        if cross {
            let all = if turned { 0..k + 1 } else { k..self.order.len() };
            for k in all { self.places[self.order[k]].y += by; }
        } else {
            let p = &mut self.places[self.order[k]];
            p.x += by;
            p.advance += by;
        }
    }
    /// What is taken back when a list says that the text is on its line again.
    fn level(&mut self, k: usize, turned: bool) {
        let y = self.places[self.order[k]].y;
        self.shift(k, -y, true, turned);
    }
    fn contextual(&mut self, s: Data, turned: bool, cross: bool, tuples: u32) -> Option<()> {
        let body = s.from(12)?;
        let (machine, values) = (Machine::new(body, 1)?, body.from(body.u32(16)? as usize)?);
        let shares = self.shares;
        let mut stack: Vec<usize> = Vec::new();
        self.walk(&machine, turned, |line, k, e| {
            if e.flags & 0x2000 != 0 { stack.clear(); }
            if let (Some(k), true) = (k, e.flags & 0x8000 != 0) {
                if stack.len() == 8 { stack.remove(0); }
                stack.push(k);
            }
            let index = usize::from(e.rest.u16(0)?);
            if index != 0xffff {
                let width = (tuples as usize).max(1);
                for i in 0..stack.len() {
                    let at = (index + i * width) * 2;
                    let raw = values.u16(at)?;
                    if raw == 0xffff { break; }
                    let k = stack.pop()?;
                    if cross && raw == 0x8000 { line.level(k, turned); continue; }
                    let more: f32 = (1..width.min(shares.len() + 1)).map(|j| values.i16(at + j * 2).map_or(0.0, f32::from) * shares[j - 1]).sum();
                    line.shift(k, f32::from(raw as i16) + more, cross, turned);
                }
                stack.clear();
            }
            Some(())
        })
    }
    fn anchors(&mut self, s: Data, turned: bool) -> Option<()> {
        let body = s.from(12)?;
        let flags = body.u32(16)?;
        let (machine, points) = (Machine::new(body, 1)?, body.from((flags & 0xff_ffff) as usize)?);
        let face = self.face;
        let ankr = face.table(b"ankr");
        let anchor = |glyph: u16, n: u16| -> Option<[f32; 2]> {
            let list = ankr.link32(8)?.from(lookup(ankr.link32(4)?, glyph, 2)? as usize)?;
            (u32::from(n) < list.u32(0)?).then(|| Some([f32::from(list.i16(4 + usize::from(n) * 4)?), f32::from(list.i16(6 + usize::from(n) * 4)?)]))?
        };
        let mut mark = None::<usize>;
        self.walk(&machine, turned, |line, k, e| {
            let index = usize::from(e.rest.u16(0)?);
            if let (Some(k), Some(m), true) = (k, mark, index != 0xffff) {
                let (on, here) = (line.glyph(m), line.glyph(k));
                let word = |i: usize, size: usize| points.u16(index * size * 2 + i * 2);
                let pair = match flags >> 30 {
                    0 => glyf::point(face, on, word(0, 2)).zip(glyf::point(face, here, word(1, 2))),
                    1 => anchor(on, word(0, 2)?).zip(anchor(here, word(1, 2)?)),
                    2 => {
                        let c = |i: usize| word(i, 4).map(|v| f32::from(v as i16));
                        Some(([c(0)?, c(1)?], [c(2)?, c(3)?]))
                    }
                    _ => None,
                };
                if let (Some((a, b)), true) = (pair, m != k) {
                    let (from, to) = (line.order[k], line.order[m]);
                    let p = &mut line.places[from];
                    (p.x, p.y, p.to, p.kind) = (a[0] - b[0], a[1] - b[1], to as i32 - from as i32, layout::MARK);
                }
            }
            if let (Some(k), true) = (k, e.flags & 0x8000 != 0) { mark = Some(k); }
            Some(())
        })
    }

    fn kern(&mut self, t: Data) -> Option<()> {
        // The first layout of the table is Microsoft's, and the second Apple's.
        let apple = t.u32(0)? == 0x1_0000;
        let count = if apple { t.u32(4)? } else { t.u16(2)?.into() };
        let mut at = if apple { 8 } else { 4 };
        for _ in 0..count.min(256) {
            let s = t.from(at)?;
            let (size, format, skip, cross, head) = if apple {
                (s.u32(0)? as usize, s.u8(5)?, s.u8(4)? & 0xa0 != 0, s.u8(4)? & 0x40 != 0, 8)
            } else {
                (usize::from(s.u16(2)?), s.u8(4)?, s.u8(5)? & 3 != 1, s.u8(5)? & 4 != 0, 6)
            };
            let sub = s.from(head)?;
            if !skip {
                let _ = match format {
                    0 if !cross => {
                        let pairs = usize::from(sub.u16(0)?);
                        self.pairs(|a, b| {
                            let key = u32::from(a) << 16 | u32::from(b);
                            let i = search(pairs, |i| Some(sub.u32(8 + i * 6)?.cmp(&key)))?;
                            sub.i16(12 + i * 6).map(f32::from)
                        });
                        Some(())
                    }
                    1 => self.older(sub, cross),
                    2 if !cross => {
                        let class = |at: usize, g: u16| -> Option<usize> {
                            let t = s.from(sub.u16(at)?.into())?;
                            g.checked_sub(t.u16(0)?).filter(|&n| n < t.u16(2).unwrap_or(0)).and_then(|n| t.u16(4 + usize::from(n) * 2)).map(usize::from)
                        };
                        self.pairs(|a, b| s.i16(class(2, a)? + class(4, b)?).map(f32::from));
                        Some(())
                    }
                    3 if !cross => {
                        let n = usize::from(sub.u16(0)?);
                        let (values, rows, columns) = (usize::from(sub.u8(2)?), usize::from(sub.u8(3)?), usize::from(sub.u8(4)?));
                        let left = 6 + values * 2;
                        self.pairs(|a, b| {
                            let (a, b) = (usize::from(a), usize::from(b));
                            if a >= n || b >= n { return None; }
                            let (l, r) = (usize::from(sub.u8(left + a)?), usize::from(sub.u8(left + n + b)?));
                            if l >= rows || r >= columns { return None; }
                            let i = usize::from(sub.u8(left + n * 2 + l * columns + r)?);
                            sub.i16(6 + i * 2).map(f32::from)
                        });
                        Some(())
                    }
                    _ => None,
                };
            }
            // A table with more pairs than its length can say is the last one.
            at += if size == 0 { return None } else { size };
        }
        Some(())
    }
    fn older(&mut self, d: Data, cross: bool) -> Option<()> {
        let machine = Machine::older(d)?;
        let mut stack: Vec<usize> = Vec::new();
        self.walk(&machine, false, |line, k, e| {
            if let (Some(k), true) = (k, e.flags & 0x8000 != 0) {
                if stack.len() == 8 { stack.remove(0); }
                stack.push(k);
            }
            let mut at = usize::from(e.flags & 0x3fff);
            if at != 0 {
                while let Some(k) = stack.pop() {
                    let raw = d.u16(at)?;
                    at += 2;
                    // The last value of a list is odd.
                    let value = (raw & !1) as i16;
                    if cross && raw & !1 == 0x8000 { line.level(k, false) } else { line.shift(k, value.into(), cross, false) }
                    if raw & 1 != 0 { break; }
                }
                stack.clear();
            }
            Some(())
        })
    }
}
