//! Apple's layout tables, for fonts that have no rules of OpenType: `morx` changes glyphs, and `kerx` and `kern` place them.
//! They are as Apple's TrueType Reference Manual has them: most are state machines that read the glyphs one by one.

use alloc::vec::Vec;

use crate::data::{range_of, search, Budget, Data, Num};
use crate::face::Face;
use crate::layout::{self, class, flag, Item, Kinds, Place};
use crate::shape::Feature;
use crate::{glyf, vary, Tag};

/// A glyph that is gone, and that the machines still see.
const DELETED: u16 = 0xffff;

/// What is found for a glyph in a lookup table, whose values have `size` bytes.
fn lookup(t: Data, glyph: u16, size: usize) -> Option<u32> {
    let read = |d: Data, at: Num| if size == 4 { d.u32(at) } else { d.u16(at).map(u32::from) };
    let g = Num::from(glyph);
    match t.u16(0)? {
        0 => read(t, g * size + 2),
        format @ (2 | 4 | 6) => {
            let (unit, count) = (t.n16(2)?, t.n16(4)?);
            let head = if format == 6 { 2 } else { 4 };
            if unit < head + if format == 4 { 2 } else { size } { return None; }
            let at = range_of(t, 12, count, unit, (head - 2, 0), glyph)?;
            let entry = at * unit + 12;
            if format != 4 { return read(t, entry + head); }
            read(t, (g - t.n16(entry + 2)?) * size + t.n16(entry + 4)?)
        }
        8 => {
            let i = g.checked_sub(t.n16(2)?).filter(|&i| i < t.n16(4).unwrap_or_default())?;
            t.u16(6 + i * 2).map(u32::from)
        }
        10 => {
            let (unit, first, count) = (t.u16(2)?, t.n16(4)?, t.n16(6)?);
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
    count: Num,
    /// The bytes of one entry.
    size: usize,
    /// The older form, with numbers of fewer bits.
    old: bool,
    /// Where the states begin, which the older form counts in its own way.
    base: Num,
}
#[derive(Clone, Copy)]
struct Entry<'a> {
    state: Num,
    flags: u16,
    rest: Data<'a>,
}
impl<'a> Machine<'a> {
    fn new(d: Data<'a>, words: usize) -> Option<Self> {
        let at = |i: i32| d.from(d.n32(i)?);
        let base = d.n32(8)?;
        Some(Self { classes: at(4)?, states: at(8)?, entries: at(12)?, count: d.n32(0)?.min(1 << 16), size: 4 + words * 2, old: false, base })
    }
    fn older(d: Data<'a>) -> Option<Self> {
        let at = |i: i32| d.from(d.n16(i)?);
        Some(Self { classes: at(2)?, states: at(4)?, entries: at(6)?, count: d.n16(0)?, size: 4, old: true, base: d.n16(4)? })
    }
    fn class(&self, glyph: u16) -> Num {
        if glyph == DELETED { return 2.into(); }
        let class = if self.old {
            let i = glyph.checked_sub(self.classes.u16(0).unwrap_or(0)).filter(|&i| i < self.classes.u16(2).unwrap_or(0));
            i.and_then(|i| self.classes.n8(Num::from(i) + 4))
        } else {
            lookup(self.classes, glyph, 2).map(Num::from)
        };
        class.filter(|&c| c < self.count).unwrap_or(1.into())
    }
    fn entry(&self, state: Num, class: Num) -> Option<Entry<'a>> {
        let cell = state * self.count + class;
        let index = if self.old { self.states.n8(cell)? } else { self.states.n16(cell * 2)? };
        let e = self.entries.part(index * self.size, self.size)?;
        let next = e.n16(0)?;
        let state = if self.old { next.checked_sub(self.base)?.over(self.count.max(1)) } else { next };
        Some(Entry { state, flags: e.u16(2)?, rest: e.from(4)? })
    }
    /// Read `items` to the end, and the end itself. `act` does what an entry asks at a place, and says where that place is now.
    fn run(&self, items: &mut Vec<Item>, mut act: impl FnMut(&mut Vec<Item>, usize, &Entry) -> Option<usize>) -> Option<()> {
        let (mut state, mut i) = (Num::default(), 0);
        // A machine may stay where it is, but not for ever, or nothing would be left for what comes after it.
        let mut left = items.len() * 16 + 256;
        loop { // reads
            left = left.checked_sub(1)?;
            let class = items.get(i).map_or(Num::default(), |it| self.class(it.glyph));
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
    parts: Vec<(Num, u32)>,
    kern: bool,
    /// How much of each of the font's regions of variation is in this face.
    shares: Vec<f32>,
}

impl Plan {
    pub fn new(face: &Face, budget: &Budget, features: &[Feature]) -> Self {
        let mut made = Self { parts: Vec::new(), kern: !features.iter().any(|f| f.tag == *b"kern" && f.value == 0), shares: shares(face, budget) }; // paid by the caller's list
        let asked: Vec<(u16, u16)> = features.iter().flat_map(|f| settings(&f.tag, f.value)).collect(); // paid by the caller's list
        let _ = made.read(face.table(b"morx", budget), &asked);
        made
    }
    fn read(&mut self, t: Data, asked: &[(u16, u16)]) -> Option<()> {
        let (budget, mut at) = (t.budget(), Num::from(8));
        for _ in budget.count(t.n32(4)?) {
            let chain = t.from(at)?;
            let mut flags = chain.u32(0)?;
            let (features, count) = (chain.n32(8)?, chain.n32(12)?);
            for i in budget.count(features) {
                let f = chain.part(16 + i * 12, 12)?;
                if asked.contains(&(f.u16(0)?, f.u16(2)?)) { flags = flags & f.u32(8)? | f.u32(4)?; }
            }
            let mut sub = features * 12 + 16;
            for _ in budget.count(count) {
                let s = chain.from(sub)?;
                let (size, coverage) = (s.n32(0)?, s.u32(4)?);
                // Those for lines that run down are left out.
                if s.u32(8)? & flags != 0 && (coverage & 0x8000_0000 == 0 || coverage & 0x2000_0000 != 0) { self.parts.push((at + sub, coverage)); }
                sub = sub + size.max(12);
            }
            at = at + chain.n32(4)?.max(16);
        }
        Some(())
    }

    pub fn substitute(&self, face: &Face, budget: &Budget, kinds: &Kinds, items: &mut Vec<Item>, backward: bool) {
        let t = face.table(b"morx", budget);
        let most = items.len() * 8 + 256;
        for &(at, coverage) in budget.each(&self.parts) {
            if budget.spend(items.len() / 2).is_none() { break; }
            let Some(body) = t.part(at, t.n32(at).unwrap_or_default()).or_else(|| t.from(at)).and_then(|s| s.from(12)) else { continue };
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
        for it in items.iter_mut() { // each once
            if it.flags & flag::SUBSTITUTED != 0 { it.flags &= !flag::HIDDEN; }
            kinds.settle(it, it.class);
        }
        // What is drawn first must not stand for later text than what follows it.
        let mut low = u32::MAX;
        for it in items.iter_mut().rev() { // each once
            low = low.min(it.cluster);
            it.cluster = low;
        }
    }

    pub fn position(&self, face: &Face, budget: &Budget, items: &[Item], places: &mut [Place], backward: bool) {
        if !self.kern { return; }
        let mut order: Vec<usize> = (0..items.len()).filter(|&i| seen(&items[i])).collect(); // each once
        if backward { order.reverse(); }
        let mut line = Line { face, budget, items, places, order, shares: &self.shares };
        let _ = if face.has(b"kerx") { line.kerx(face.table(b"kerx", budget)) } else { line.kern(face.table(b"kern", budget)) };
    }
}

/// Kerning alone, for a font that has a table of it and no rules of OpenType for it. Marks are passed over.
pub(crate) fn kern(face: &Face, budget: &Budget, shares: &[f32], items: &[Item], places: &mut [Place], backward: bool) {
    let mut order: Vec<usize> = (0..items.len()).filter(|&i| seen(&items[i]) && items[i].class != class::MARK).collect(); // each once
    if backward { order.reverse(); }
    let mut line = Line { face, budget, items, places, order, shares };
    let _ = if face.has(b"kerx") { line.kerx(face.table(b"kerx", budget)) } else { line.kern(face.table(b"kern", budget)) };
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
    let low = items.iter().map(|it| it.cluster).min().unwrap_or(0); // paid by the caller
    for it in items { // paid by the caller
        it.cluster = low;
    }
}

fn rearrange(d: Data, items: &mut Vec<Item>) -> Option<()> {
    /// How many are taken from the front and from the end for each verb, and which of the two pairs is turned around.
    const VERBS: [(usize, usize, bool, bool); 16] = [
        (0, 0, false, false), (1, 0, false, false), (0, 1, false, false), (1, 1, false, false), (2, 0, false, false), (2, 0, true, false), (0, 2, false, false), (0, 2, false, true),
        (1, 2, false, false), (1, 2, false, true), (2, 1, false, false), (2, 1, true, false), (2, 2, false, false), (2, 2, true, false), (2, 2, false, true), (2, 2, true, true),
    ];
    let (mut first, mut last) = (None, None);
    let budget = d.budget();
    Machine::new(d, 0)?.run(items, |items, i, e| {
        let here = (i < items.len()).then_some(i);
        if e.flags & 0x8000 != 0 { first = here; }
        if e.flags & 0x2000 != 0 { last = here; }
        let (front, back, turn_front, turn_back) = VERBS[usize::from(e.flags & 15)];
        if let (Some(a), Some(b), true) = (first, last, front + back > 0) {
            if a <= b && b < items.len() && b - a + 1 >= front + back {
                budget.spend(b - a)?;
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
    let tables = d.from(d.n32(16)?)?;
    let change = |index: u16, glyph: u16| -> Option<u16> {
        if index == 0xffff || glyph == DELETED { return None; }
        lookup(tables.from(tables.n32(Num::from(index) * 4)?)?, glyph, 2).filter(|&g| g != 0).map(|g| g as u16)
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
    let at = |i: i32| d.from(d.n32(i)?);
    let (actions, components, made) = (at(16)?, at(20)?, at(24)?);
    let mut stack: Vec<usize> = Vec::new();
    Machine::new(d, 1)?.run(items, |items, i, e| {
        if e.flags & 0x8000 != 0 && i < items.len() && stack.last() != Some(&i) {
            if stack.len() == 64 { stack.remove(0); }
            stack.push(i);
        }
        if e.flags & 0x2000 != 0 {
            let (mut action, mut sum) = (e.rest.n16(0)?, 0i64);
            let mut gone: Vec<usize> = Vec::new();
            let mut formed: Vec<usize> = Vec::new();
            while let Some(place) = stack.pop() { // reads
                let Some(a) = actions.u32(action * 4) else { break };
                action = action + 1;
                let offset = i64::from((a << 2) as i32 >> 2);
                let index = i64::from(items[place].glyph) + offset;
                let Some(part) = u32::try_from(index).ok().and_then(|i| components.u16(Num::from(i) * 2)) else { break };
                sum += i64::from(part);
                if a & 0xc000_0000 != 0 {
                    let Some(glyph) = u32::try_from(sum).ok().and_then(|i| made.u16(Num::from(i) * 2)) else { break };
                    let low = gone.iter().chain([&place]).map(|&g| items[g].cluster).min().unwrap_or(0); // 64 at most
                    put(&mut items[place], glyph);
                    items[place].cluster = low;
                    for g in gone.drain(..) { // each was read
                        items[g].glyph = DELETED;
                    }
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
    for it in d.budget().each(items.iter_mut()).filter(|it| it.glyph != DELETED) {
        if let Some(g) = lookup(d, it.glyph, 2).filter(|&g| g != 0) { put(it, g as u16); }
    }
    Some(())
}

fn insert(d: Data, items: &mut Vec<Item>, most: usize) -> Option<()> {
    let glyphs = d.from(d.n32(16)?)?;
    let mut mark = None::<usize>;
    Machine::new(d, 2)?.run(items, |items, i, e| {
        let mut i = i;
        let add = |items: &mut Vec<Item>, at: usize, before: bool, index: u16, count: usize| -> usize {
            if index == 0xffff || count == 0 || items.is_empty() || items.len() + count > most { return 0; }
            let like = items[at.min(items.len() - 1)];
            let to = if before { at } else { at + 1 }.min(items.len());
            // Four items that are moved are as much as one read.
            if glyphs.budget().spend((items.len() - to) / 4).is_none() { return 0; }
            let new: Vec<Item> = glyphs.budget().count(count).filter_map(|k| glyphs.u16((k + index) * 2)).map(|glyph| Item { glyph, flags: flag::SUBSTITUTED, class: class::BASE, ..like }).collect();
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
pub(crate) fn shares(face: &Face, budget: &Budget) -> Vec<f32> {
    let gvar = face.table(b"gvar", budget);
    let read = || {
        let (axes, count) = (gvar.n16(4)?, gvar.n16(6)?);
        let peaks = gvar.link32(8)?;
        Some(budget.count(count).map(|i| {
            budget.count(axes).map(|a| {
                let (at, peak) = (face.place().get(a.at()).copied().unwrap_or(0.0), peaks.f2dot14((i * axes + a) * 2).unwrap_or(0.0));
                vary::share(at, peak.min(0.0), peak, peak.max(0.0))
            }).product()
        }).collect())
    };
    read().unwrap_or_default()
}

struct Line<'a> {
    face: &'a Face,
    budget: &'a Budget,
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
        let budget = self.budget;
        for k in budget.each(1..self.order.len()) {
            if let Some(v) = value(self.glyph(k - 1), self.glyph(k)) { self.places[self.order[k - 1]].advance += v; }
        }
    }
    fn kerx(&mut self, t: Data) -> Option<()> {
        let mut at = Num::from(8);
        for _ in t.budget().count(t.n32(4)?) {
            let s = t.from(at)?;
            let (size, coverage, tuples) = (s.n32(0)?, s.u32(4)?, if t.u16(0)? >= 4 { s.n32(8)? } else { Num::default() });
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
            at = at + size.max(12);
        }
        Some(())
    }
    /// A value, or where the table varies the default and what each region adds to it.
    fn value(s: Data, raw: u32, long: bool, tuples: Num, shares: &[f32], base: Num) -> Option<f32> {
        if tuples == 0 { return Some(if long { raw as i32 as f32 } else { f32::from(raw as u16 as i16) }); }
        let v = s.from(base + raw)?;
        Some(f32::from(v.i16(0)?) + Self::more(v, tuples, shares))
    }
    /// What the regions add to the value with which `v` begins.
    fn more(v: Data, tuples: Num, shares: &[f32]) -> f32 {
        v.budget().each(shares).enumerate().take(tuples.at().saturating_sub(1)).map(|(i, share)| v.i16(i * 2 + 2).map_or(0.0, f32::from) * share).sum()
    }
    fn list(&mut self, s: Data, tuples: Num) -> Option<()> {
        let count = s.n32(12)?;
        let shares = self.shares;
        self.pairs(|a, b| {
            let key = u32::from(a) << 16 | u32::from(b);
            let i = search(count, |i| Some(s.u32(28 + i * 6)?.cmp(&key)))?;
            Self::value(s, s.u16(32 + i * 6)?.into(), false, tuples, shares, Num::default())
        });
        Some(())
    }
    fn grid(&mut self, s: Data) -> Option<()> {
        let (left, right, array) = (s.from(s.n32(16)?)?, s.from(s.n32(20)?)?, s.n32(24)?);
        self.pairs(|a, b| {
            let (l, r) = (Num::from(lookup(left, a, 2)?), Num::from(lookup(right, b, 2)?));
            // The rows are counted from the array, or from the table with the array's place in it.
            let at = if l >= array { l } else { array + l };
            s.i16(at + r).map(f32::from)
        });
        Some(())
    }
    fn indexed(&mut self, s: Data, tuples: Num) -> Option<()> {
        let long = s.u32(12)? & 1 != 0;
        let at = |i: i32| s.n32(i);
        let (rows, columns, array) = (s.from(at(20)?)?, s.from(at(24)?)?, s.from(at(28)?)?);
        let vectors = if tuples > 0 { at(32)? } else { Num::default() };
        let (size, shares) = (if long { 4 } else { 2 }, self.shares);
        self.pairs(|a, b| {
            let at = (Num::from(lookup(rows, a, size).unwrap_or(0)) + lookup(columns, b, size).unwrap_or(0)) * size;
            let raw = if long { array.u32(at)? } else { array.u16(at)?.into() };
            Self::value(s, raw, long, tuples, shares, vectors)
        });
        Some(())
    }
    /// Let a machine read the glyphs as they are, in the order of the line or against it. `act` is told the place in `order`.
    fn walk(&mut self, machine: &Machine, turned: bool, mut act: impl FnMut(&mut Self, Option<usize>, &Entry) -> Option<()>) -> Option<()> {
        self.budget.spend(self.order.len())?;
        let mut read: Vec<Item> = self.order.iter().map(|&i| self.items[i]).collect(); // paid above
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
            if self.budget.spend(all.len() / 2).is_none() { return; }
            for k in all { // paid above
                self.places[self.order[k]].y += by;
            }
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
    fn contextual(&mut self, s: Data, turned: bool, cross: bool, tuples: Num) -> Option<()> {
        let body = s.from(12)?;
        let (machine, values) = (Machine::new(body, 1)?, body.from(body.n32(16)?)?);
        let shares = self.shares;
        let mut stack: Vec<usize> = Vec::new();
        self.walk(&machine, turned, |line, k, e| {
            if e.flags & 0x2000 != 0 { stack.clear(); }
            if let (Some(k), true) = (k, e.flags & 0x8000 != 0) {
                if stack.len() == 8 { stack.remove(0); }
                stack.push(k);
            }
            let index = e.rest.n16(0)?;
            if index != 0xffff {
                let width = tuples.max(1);
                for i in 0..stack.len() { // eight turns
                    let value = values.from((width * i + index) * 2)?;
                    let raw = value.u16(0)?;
                    if raw == 0xffff { break; }
                    let k = stack.pop()?;
                    if cross && raw == 0x8000 { line.level(k, turned); continue; }
                    line.shift(k, f32::from(raw as i16) + Self::more(value, width, shares), cross, turned);
                }
                stack.clear();
            }
            Some(())
        })
    }
    fn anchors(&mut self, s: Data, turned: bool) -> Option<()> {
        let body = s.from(12)?;
        let flags = body.u32(16)?;
        let (machine, points) = (Machine::new(body, 1)?, body.from(flags & 0xff_ffff)?);
        let (face, budget) = (self.face, self.budget);
        let ankr = face.table(b"ankr", budget);
        let anchor = |glyph: u16, n: u16| -> Option<[f32; 2]> {
            let list = ankr.link32(8)?.from(lookup(ankr.link32(4)?, glyph, 2)?)?;
            let at = Num::from(Some(n).filter(|&n| list.u32(0).is_some_and(|all| u32::from(n) < all))?) * 4 + 4;
            Some([list.i16(at)?.into(), list.i16(at + 2)?.into()])
        };
        let mut mark = None::<usize>;
        self.walk(&machine, turned, |line, k, e| {
            let index = e.rest.n16(0)?;
            if let (Some(k), Some(m), true) = (k, mark, index != 0xffff) {
                let (on, here) = (line.glyph(m), line.glyph(k));
                let word = |i: i32, size: i32| points.u16(index * size * 2 + i * 2);
                let pair = match flags >> 30 {
                    0 => glyf::point(face, budget, on, word(0, 2)).zip(glyf::point(face, budget, here, word(1, 2))),
                    1 => anchor(on, word(0, 2)?).zip(anchor(here, word(1, 2)?)),
                    2 => {
                        let c = |i: i32| word(i, 4).map(|v| f32::from(v as i16));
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
        let count = if apple { t.n32(4)? } else { t.n16(2)? };
        let mut at = Num::from(if apple { 8 } else { 4 });
        for _ in t.budget().count(count) {
            let s = t.from(at)?;
            let (size, format, skip, cross, head) = if apple {
                (s.n32(0)?, s.u8(5)?, s.u8(4)? & 0xa0 != 0, s.u8(4)? & 0x40 != 0, 8)
            } else {
                (s.n16(2)?, s.u8(4)?, s.u8(5)? & 3 != 1, s.u8(5)? & 4 != 0, 6)
            };
            let sub = s.from(head)?;
            if !skip {
                let _ = match format {
                    0 if !cross => {
                        let pairs = sub.n16(0)?;
                        self.pairs(|a, b| {
                            let key = u32::from(a) << 16 | u32::from(b);
                            let i = search(pairs, |i| Some(sub.u32(8 + i * 6)?.cmp(&key)))?;
                            sub.i16(12 + i * 6).map(f32::from)
                        });
                        Some(())
                    }
                    1 => self.older(sub, cross),
                    2 if !cross => {
                        let class = |at: i32, g: u16| -> Option<Num> {
                            let t = s.from(sub.n16(at)?)?;
                            g.checked_sub(t.u16(0)?).filter(|&n| n < t.u16(2).unwrap_or(0)).and_then(|n| t.n16(Num::from(n) * 2 + 4))
                        };
                        self.pairs(|a, b| s.i16(class(2, a)? + class(4, b)?).map(f32::from));
                        Some(())
                    }
                    3 if !cross => {
                        let n = sub.n16(0)?;
                        let (values, rows, columns) = (sub.n8(2)?, sub.n8(3)?, sub.n8(4)?);
                        let left = values * 2 + 6;
                        self.pairs(|a, b| {
                            let (a, b) = (Num::from(a), Num::from(b));
                            if a >= n || b >= n { return None; }
                            let (l, r) = (sub.n8(left + a)?, sub.n8(left + n + b)?);
                            if l >= rows || r >= columns { return None; }
                            let i = sub.n8(left + n * 2 + l * columns + r)?;
                            sub.i16(6 + i * 2).map(f32::from)
                        });
                        Some(())
                    }
                    _ => None,
                };
            }
            // A table with more pairs than its length can say is the last one.
            at = at + if size == 0 { return None } else { size };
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
            let mut at = Num::from(e.flags & 0x3fff);
            if at != 0 {
                while let Some(k) = stack.pop() { // reads
                    let raw = d.u16(at)?;
                    at = at + 2;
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
