//! OpenType's layout tables: `GSUB`, which puts glyphs in the place of others, `GPOS`, which moves them, and `GDEF`, which
//! says what each glyph is.

use alloc::vec::Vec;
use core::cmp::Ordering;

use crate::data::{search, Data};
use crate::vary;
use crate::Tag;

/// A glyph on its way from a character to its place.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Item {
    pub glyph: u16,
    /// The features that are on for it.
    pub mask: u32,
    pub cluster: u32,
    /// The character that it was made from first.
    pub c: u32,
    /// What `GDEF` says it is.
    pub class: u8,
    pub mark_class: u8,
    /// The ligature that it is, or that a mark is on, and which of its parts. For a ligature `part` is 0.
    pub ligature: u8,
    pub part: u8,
    pub parts: u8,
    pub flags: u8,
    pub syllable: u16,
    pub category: u8,
    pub order: u8,
}
pub(crate) mod class {
    pub const BASE: u8 = 1;
    pub const LIGATURE: u8 = 2;
    pub const MARK: u8 = 3;
}
pub(crate) mod flag {
    /// It is the glyph of a character that is not seen, and no rule has changed it.
    pub const HIDDEN: u8 = 1;
    pub const NON_JOINER: u8 = 2;
    pub const JOINER: u8 = 4;
    /// A rule put it here.
    pub const SUBSTITUTED: u8 = 8;
    pub const LIGATED: u8 = 16;
    pub const MULTIPLIED: u8 = 32;
}

/// Where a glyph goes, in the font's units.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Place {
    pub advance: f32,
    pub x: f32,
    pub y: f32,
    /// How far back or on the glyph is that this one is attached to, and how.
    pub to: i32,
    pub kind: u8,
}
pub(crate) const MARK: u8 = 1;
pub(crate) const CURSIVE: u8 = 2;

/// Which glyphs a rule may begin with, as far as it can be told at once: three sets of the numbers' bits.
#[derive(Clone, Copy, Default)]
struct Digest([u64; 3]);
impl Digest {
    const SHIFTS: [u32; 3] = [0, 4, 9];
    fn add(&mut self, from: u16, to: u16) {
        for (set, by) in self.0.iter_mut().zip(Self::SHIFTS) {
            let (a, b) = (u32::from(from) >> by, u32::from(to) >> by);
            if b - a >= 63 { *set = u64::MAX } else { for v in a..=b { *set |= 1 << (v & 63); } }
        }
    }
    fn join(&mut self, other: &Self) {
        for (a, b) in self.0.iter_mut().zip(other.0) { *a |= b; }
    }
    fn may(&self, glyph: u16) -> bool {
        self.0.iter().zip(Self::SHIFTS).all(|(set, by)| set >> (glyph >> by & 63) & 1 != 0)
    }
}

struct Rule {
    at: u32,
    kind: u8,
    first: Digest,
}
pub(crate) struct Lookup {
    flags: u16,
    set: u16,
    rules: Vec<Rule>,
    first: Digest,
}
/// `GSUB` or `GPOS`, with what is asked of its lookups most often.
#[derive(Default)]
pub(crate) struct Table {
    pub lookups: Vec<Lookup>,
}
/// The rules, the entries of their coverage tables, and the lookups of features that are read of one table, so that a
/// damaged one ends.
const RULES: usize = 100_000;
const COVERED: usize = 8_000_000;
const NAMED: usize = 200_000;

impl Table {
    pub fn parse(d: Data, positions: bool) -> Self {
        let (mut left, mut covered) = (RULES, COVERED);
        let mut read = || {
            let list = d.link16(8)?;
            let mut lookups = Vec::new();
            for i in 0..usize::from(list.u16(0)?) {
                let mut made = Lookup { flags: 0, set: 0, rules: Vec::new(), first: Digest::default() };
                if let Some(l) = list.link16(2 + i * 2) {
                    let base = d.len() - l.len();
                    let (kind, count) = (l.u16(0).unwrap_or(0), usize::from(l.u16(4).unwrap_or(0)));
                    made.flags = l.u16(2).unwrap_or(0);
                    made.set = l.u16(6 + count * 2).unwrap_or(0);
                    for k in 0..count.min(left) {
                        let Some(mut at) = l.u16(6 + k * 2).map(|o| base + usize::from(o)) else { break };
                        let mut kind = kind;
                        if kind == if positions { 9 } else { 7 } {
                            let (Some(real), Some(by)) = (d.u16(at + 2), d.u32(at + 4)) else { continue };
                            (kind, at) = (real, at.saturating_add(by as usize));
                        }
                        if let Some(first) = d.from(at).and_then(|s| beginnings(s, kind, positions, &mut covered)) {
                            made.first.join(&first);
                            made.rules.push(Rule { at: at as u32, kind: kind as u8, first });
                        }
                    }
                    left -= count.min(left);
                }
                lookups.push(made);
            }
            Some(lookups)
        };
        Self { lookups: read().unwrap_or_default() }
    }
}

/// The glyphs that a rule may begin with.
fn beginnings(s: Data, kind: u16, positions: bool, left: &mut usize) -> Option<Digest> {
    let context = if positions { 7 } else { 5 };
    let coverage = if kind == context && s.u16(0)? == 3 {
        s.link16(6)?
    } else if kind == context + 1 && s.u16(0)? == 3 {
        s.link16(4 + usize::from(s.u16(2)?) * 2 + 2)?
    } else {
        s.link16(2)?
    };
    let mut set = Digest::default();
    let count = usize::from(coverage.u16(2)?);
    *left = left.checked_sub(count)?;
    match coverage.u16(0)? {
        1 => for i in 0..count { let g = coverage.u16(4 + i * 2)?; set.add(g, g); },
        2 => for i in 0..count { let (a, b) = (coverage.u16(4 + i * 6)?, coverage.u16(6 + i * 6)?); if a <= b { set.add(a, b); } },
        _ => return None,
    }
    Some(set)
}

/// The place of a glyph in a coverage table.
fn covered(d: Data, glyph: u16) -> Option<usize> {
    let count = usize::from(d.u16(2)?);
    match d.u16(0)? {
        1 => search(count, |i| Some(d.u16(4 + i * 2)?.cmp(&glyph))),
        2 => {
            let i = search(count, |i| Some(within(glyph, d.u16(4 + i * 6)?, d.u16(6 + i * 6)?)))?;
            Some(usize::from(d.u16(8 + i * 6)?) + usize::from(glyph - d.u16(4 + i * 6)?))
        }
        _ => None,
    }
}
fn within(glyph: u16, from: u16, to: u16) -> Ordering {
    if glyph < from { Ordering::Greater } else if glyph > to { Ordering::Less } else { Ordering::Equal }
}
/// The class of a glyph. Glyphs that a table does not name are of class 0.
pub(crate) fn class_of(d: Data, glyph: u16) -> u16 {
    let find = || match d.u16(0)? {
        1 => d.u16(6 + 2 * usize::from(glyph.checked_sub(d.u16(2)?).filter(|&n| n < d.u16(4).unwrap_or(0))?)),
        2 => {
            let i = search(usize::from(d.u16(2)?), |i| Some(within(glyph, d.u16(4 + i * 6)?, d.u16(6 + i * 6)?)))?;
            d.u16(8 + i * 6)
        }
        _ => None,
    };
    find().unwrap_or(0)
}

/// What `GDEF` has.
#[derive(Clone, Copy, Default)]
pub(crate) struct Kinds<'a> {
    pub classes: Option<Data<'a>>,
    marks: Option<Data<'a>>,
    sets: Option<Data<'a>>,
    pub store: Option<Data<'a>>,
}
impl<'a> Kinds<'a> {
    pub fn read(d: Data<'a>) -> Self {
        let minor = d.u16(2).unwrap_or(0);
        Self {
            classes: d.link16(4),
            marks: d.link16(10),
            sets: if minor >= 2 { d.link16(12) } else { None },
            store: if minor >= 3 { d.link32(14) } else { None },
        }
    }
    /// Say what an item is after its glyph changed. `mark` is what Unicode says, for a font that does not.
    pub fn settle(&self, item: &mut Item, guess: u8) {
        item.class = match self.classes {
            Some(d) => class_of(d, item.glyph) as u8,
            None => guess,
        };
        item.mark_class = match self.marks {
            Some(d) if item.class == class::MARK => class_of(d, item.glyph) as u8,
            _ => 0,
        };
    }
    fn in_set(&self, set: u16, glyph: u16) -> bool {
        let find = || {
            let d = self.sets?;
            covered(d.link32(4 + 4 * usize::from(Some(set).filter(|&s| s < d.u16(2).unwrap_or(0))?))?, glyph)
        };
        find().is_some()
    }
}

/// The lookups of each feature that a font has for a script and a language.
pub(crate) struct Features {
    pub script: Option<Tag>,
    pub all: Vec<(Tag, Vec<u16>)>,
    pub required: Vec<u16>,
}
pub(crate) fn features(d: Data, scripts: &[Tag], language: Option<Tag>, place: &[f32]) -> Features {
    let mut made = Features { script: None, all: Vec::new(), required: Vec::new() };
    let mut left = NAMED;
    let mut read = || {
        let (list, names) = (d.link16(4)?, d.link16(6)?);
        let find = |tag: &Tag| (0..usize::from(list.u16(0)?)).find(|i| list.tag(2 + i * 6) == Some(*tag)).and_then(|i| list.link16(6 + i * 6));
        let (tag, script) = scripts.iter().find_map(|t| find(t).map(|s| (*t, s)))?;
        made.script = Some(tag);
        let wanted = language.and_then(|l| (0..usize::from(script.u16(2)?)).find(|i| script.tag(4 + i * 6) == Some(l)).and_then(|i| script.link16(8 + i * 6)));
        let system = wanted.or_else(|| script.link16(0))?;
        let other = variation(d, place);
        let mut lookups = |index: u16| -> Option<Vec<u16>> {
            let plain = names.link16(6 + usize::from(index) * 6);
            let f = other.and_then(|o| (0..usize::from(o.u16(4)?).min(4096)).find(|i| o.u16(6 + i * 6) == Some(index)).and_then(|i| o.link32(8 + i * 6))).or(plain)?;
            let count = usize::from(f.u16(2)?);
            left = left.checked_sub(count)?;
            (0..count).map(|i| f.u16(4 + i * 2)).collect()
        };
        match system.u16(2)? {
            0xffff => {}
            index => made.required = lookups(index).unwrap_or_default(),
        }
        for i in 0..usize::from(system.u16(4)?) {
            let index = system.u16(6 + i * 2)?;
            if let (Some(tag), Some(list)) = (names.tag(2 + usize::from(index) * 6), lookups(index)) {
                made.all.push((tag, list));
            }
        }
        Some(())
    };
    let _ = read();
    made
}
/// The features that are others at this place on the font's axes.
fn variation<'a>(d: Data<'a>, place: &[f32]) -> Option<Data<'a>> {
    let list = d.link32(10).filter(|_| !place.is_empty() && d.u16(2) >= Some(1))?;
    (0..list.u32(4)?.min(1000) as usize).find_map(|i| {
        let holds = match list.link32(8 + i * 8) {
            None => true,
            Some(set) => (0..usize::from(set.u16(0)?)).all(|k| {
                let check = || {
                    let c = set.link32(2 + k * 4)?;
                    let at = place.get(usize::from(c.u16(2)?)).copied().unwrap_or(0.0);
                    Some(c.u16(0)? == 1 && (c.f2dot14(4)?..=c.f2dot14(6)?).contains(&at))
                };
                check().unwrap_or(false)
            }),
        };
        if holds { list.link32(12 + i * 8) } else { None }
    })
}

/// Which glyphs that are not seen a rule passes over.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Joiners {
    /// All, but that a non-joiner keeps what is on its two sides from becoming one.
    Pass,
    /// None of the two joiners: a rule that means one names it.
    Keep,
}

/// What is at work while the lookups of a table go over a text.
pub(crate) struct Work<'a> {
    pub d: Data<'a>,
    pub table: &'a Table,
    pub kinds: Kinds<'a>,
    pub items: &'a mut Vec<Item>,
    pub places: &'a mut Vec<Place>,
    pub positions: bool,
    pub place: &'a [f32],
    pub backward: bool,
    pub joiners: Joiners,
    /// Rules stay within a syllable.
    pub by_syllable: bool,
    /// How much may still be done, and how long the text may become.
    pub left: u32,
    pub longest: usize,
    pub ligatures: u8,
    flags: u16,
    set: u16,
    mask: u32,
    depth: u8,
    /// Which alternative an alternate rule takes, from 1.
    pub choice: u16,
}

/// A rule that matches names at most so many glyphs.
const INPUTS: usize = 64;
type Inputs = [usize; INPUTS];

impl<'a> Work<'a> {
    #[allow(clippy::too_many_arguments)]
    pub fn new(d: Data<'a>, table: &'a Table, kinds: Kinds<'a>, items: &'a mut Vec<Item>, places: &'a mut Vec<Place>, positions: bool, place: &'a [f32], backward: bool) -> Self {
        let n = items.len();
        Self {
            d, table, kinds, items, places, positions, place, backward, joiners: Joiners::Pass, by_syllable: false, left: (n as u32).saturating_mul(4096).max(1 << 18), longest: (n * 32).max(4096),
            ligatures: 0, flags: 0, set: 0, mask: 0, depth: 0, choice: 1,
        }
    }

    /// Let one lookup go over the whole text, for the items that have a bit of `mask`.
    pub fn over(&mut self, index: u16, mask: u32) {
        let Some(l) = self.table.lookups.get(usize::from(index)) else { return };
        (self.flags, self.set, self.mask) = (l.flags, l.set, mask);
        let reverse = !self.positions && l.rules.iter().any(|r| r.kind == 8);
        if reverse {
            for i in (0..self.items.len()).rev() {
                let it = &self.items[i];
                if it.mask & mask != 0 && l.first.may(it.glyph) && !self.ignored(it) { self.reverse(l, i); }
            }
            return;
        }
        let mut i = 0;
        while i < self.items.len() && self.left > 0 {
            let it = &self.items[i];
            i = if it.mask & mask != 0 && l.first.may(it.glyph) && !self.ignored(it) { self.at(l, i).unwrap_or(i + 1).max(i + 1) } else { i + 1 };
        }
    }

    /// Use the first rule of a lookup that matches at `i`. It says where to go on.
    fn at(&mut self, l: &'a Lookup, i: usize) -> Option<usize> {
        let glyph = self.items[i].glyph;
        for rule in &l.rules {
            self.left = self.left.checked_sub(1)?;
            if rule.first.may(glyph) {
                let s = self.d.from(rule.at as usize)?;
                let next = if self.positions { self.position(s, rule.kind, i) } else { self.substitute(s, rule.kind, i) };
                if next.is_some() {
                    return next;
                }
            }
        }
        None
    }

    /// The lookup's flags say that it does not see this glyph.
    fn ignored(&self, it: &Item) -> bool {
        match it.class {
            class::BASE => self.flags & 2 != 0,
            class::LIGATURE => self.flags & 4 != 0,
            class::MARK => {
                self.flags & 8 != 0
                    || if self.flags & 0x10 != 0 { !self.kinds.in_set(self.set, it.glyph) } else { self.flags & 0xff00 != 0 && self.flags >> 8 != u16::from(it.mark_class) }
            }
            _ => false,
        }
    }
    /// A glyph that is not seen, which a rule passes over unless it names it. In what a rule changes, a non-joiner is not.
    fn passed(&self, it: &Item, context: bool) -> bool {
        if it.flags & flag::HIDDEN == 0 {
            return false;
        }
        // A non-joiner parts two letters, so nothing draws them closer.
        if self.positions {
            return it.flags & flag::NON_JOINER == 0;
        }
        match self.joiners {
            Joiners::Pass => context || it.flags & flag::NON_JOINER == 0,
            Joiners::Keep => it.flags & (flag::NON_JOINER | flag::JOINER) == 0,
        }
    }

    /// The next item after `i`, or before it, that a rule sees and that `fits`.
    fn next(&self, mut i: usize, back: bool, context: bool, mask: u32, syllable: u16, fits: impl Fn(u16) -> bool) -> Option<usize> {
        loop {
            i = if back { i.checked_sub(1)? } else { i + 1 };
            let it = self.items.get(i)?;
            if self.by_syllable && it.syllable != syllable {
                return None;
            }
            if self.ignored(it) {
                continue;
            }
            if (context || it.mask & mask != 0) && fits(it.glyph) {
                return Some(i);
            }
            if !self.passed(it, context) {
                return None;
            }
        }
    }

    /// The items that a rule changes: the one at `i` and `count - 1` more, of which number `k` fits `fits(k, glyph)`.
    fn inputs(&mut self, i: usize, count: usize, fits: impl Fn(usize, u16) -> Option<bool>) -> Option<Inputs> {
        if count == 0 || count > INPUTS {
            return None;
        }
        let mut all = [i; INPUTS];
        let first = self.items[i];
        for k in 1..count {
            self.left = self.left.checked_sub(1)?;
            all[k] = self.next(all[k - 1], false, false, self.mask, first.syllable, |g| fits(k, g) == Some(true))?;
            // Marks on different parts of a ligature stay apart, and marks on a ligature go with it.
            let it = &self.items[all[k]];
            let apart = if first.ligature != 0 && first.part != 0 { (it.ligature, it.part) != (first.ligature, first.part) } else { it.ligature != 0 && it.part != 0 && it.ligature != first.ligature };
            if apart {
                return None;
            }
        }
        Some(all)
    }
    /// What has to come before and after the items that a rule changes.
    fn around(&mut self, first: usize, last: usize, before: usize, after: usize, fits_before: impl Fn(usize, u16) -> Option<bool>, fits_after: impl Fn(usize, u16) -> Option<bool>) -> Option<()> {
        self.left = self.left.checked_sub((before + after) as u32)?;
        let syllable = self.items[first].syllable;
        let mut at = first;
        for k in 0..before { at = self.next(at, true, true, 0, syllable, |g| fits_before(k, g) == Some(true))?; }
        at = last;
        for k in 0..after { at = self.next(at, false, true, 0, syllable, |g| fits_after(k, g) == Some(true))?; }
        Some(())
    }

    // ---- what both tables have: rules by context -----------------------------------------------

    fn context(&mut self, s: Data<'a>, i: usize) -> Option<usize> {
        let glyph = self.items[i].glyph;
        let format = s.u16(0)?;
        if format == 3 {
            let (count, actions) = (usize::from(s.u16(2)?), usize::from(s.u16(4)?));
            covered(s.link16(6)?, glyph)?;
            let all = self.inputs(i, count, |k, g| Some(covered(s.link16(6 + k * 2)?, g).is_some()))?;
            return self.act(s.from(6 + count * 2)?, actions, all, count);
        }
        let place = covered(s.link16(2)?, glyph)?;
        let classes = if format == 2 { Some(s.link16(4)?) } else { None };
        let (base, index) = if let Some(c) = classes { (6, usize::from(class_of(c, glyph))) } else { (4, place) };
        let sets = usize::from(s.u16(base)?);
        let set = s.link16(base + 2 + index * 2).filter(|_| index < sets)?;
        for r in 0..usize::from(set.u16(0)?) {
            let r = set.link16(2 + r * 2)?;
            let (count, actions) = (usize::from(r.u16(0)?), usize::from(r.u16(2)?));
            let fits = |k: usize, g: u16| Some(r.u16(4 + (k - 1) * 2)? == classes.map_or(g, |c| class_of(c, g)));
            if let Some(all) = self.inputs(i, count, fits) {
                return self.act(r.from(4 + (count - 1) * 2)?, actions, all, count);
            }
            self.left = self.left.checked_sub(1)?;
        }
        None
    }

    fn chain(&mut self, s: Data<'a>, i: usize) -> Option<usize> {
        let glyph = self.items[i].glyph;
        let format = s.u16(0)?;
        if format == 3 {
            let before = usize::from(s.u16(2)?);
            let input = s.from(4 + before * 2)?;
            let count = usize::from(input.u16(0)?);
            let after = input.from(2 + count * 2)?;
            let later = usize::from(after.u16(0)?);
            let seen = |d: Data, g| covered(d, g).is_some();
            covered(s.link16(6 + before * 2)?, glyph)?;
            let all = self.inputs(i, count, |k, g| Some(seen(s.link16(6 + before * 2 + k * 2)?, g)))?;
            let end = 8 + (before + count) * 2;
            self.around(i, all[count - 1], before, later, |k, g| Some(seen(s.link16(4 + k * 2)?, g)), |k, g| Some(seen(s.link16(end + k * 2)?, g)))?;
            let actions = after.from(2 + later * 2)?;
            return self.act(actions.from(2)?, actions.u16(0)?.into(), all, count);
        }
        let place = covered(s.link16(2)?, glyph)?;
        let classes = if format == 2 { Some([s.link16(4), s.link16(6), s.link16(8)]) } else { None };
        let of = |which: usize, g: u16| classes.map_or(g, |c| c[which].map_or(0, |d| class_of(d, g)));
        let (base, index) = if classes.is_some() { (10, usize::from(of(1, glyph))) } else { (4, place) };
        let sets = usize::from(s.u16(base)?);
        let set = s.link16(base + 2 + index * 2).filter(|_| index < sets)?;
        for r in 0..usize::from(set.u16(0)?) {
            self.left = self.left.checked_sub(1)?;
            let r = set.link16(2 + r * 2)?;
            let before = usize::from(r.u16(0)?);
            let input = r.from(2 + before * 2)?;
            let count = usize::from(input.u16(0)?);
            let Some(all) = self.inputs(i, count, |k, g| Some(input.u16(k * 2)? == of(1, g))) else { continue };
            let after = input.from(2 + (count - 1) * 2)?;
            let later = usize::from(after.u16(0)?);
            if self.around(i, all[count - 1], before, later, |k, g| Some(r.u16(2 + k * 2)? == of(0, g)), |k, g| Some(after.u16(2 + k * 2)? == of(2, g))).is_some() {
                let actions = after.from(2 + later * 2)?;
                return self.act(actions.from(2)?, actions.u16(0)?.into(), all, count);
            }
        }
        None
    }

    /// Use the lookups that a rule names on the items that matched.
    fn act(&mut self, actions: Data<'a>, count: usize, mut all: Inputs, mut matched: usize) -> Option<usize> {
        if self.depth >= 8 {
            return None;
        }
        let kept = (self.flags, self.set);
        self.depth += 1;
        for a in 0..count {
            let (Some(k), Some(index)) = (actions.u16(a * 4), actions.u16(a * 4 + 2)) else { break };
            let k = usize::from(k);
            let Some(l) = self.table.lookups.get(usize::from(index)) else { continue };
            if k >= matched || all[k] >= self.items.len() || self.left == 0 {
                continue;
            }
            (self.flags, self.set) = (l.flags, l.set);
            let (at, before) = (all[k], self.items.len());
            if self.ignored(&self.items[at]) || !l.first.may(self.items[at].glyph) {
                continue;
            }
            if l.rules.iter().any(|r| r.kind == 8) && !self.positions { self.reverse(l, at); } else { self.at(l, at); }
            // What the others are moves on by what was put in or taken out.
            let after = self.items.len();
            if after > before {
                let more = (after - before).min(INPUTS - matched);
                all.copy_within(k + 1..matched, k + 1 + more);
                for (n, place) in all[k + 1..k + 1 + more].iter_mut().enumerate() { *place = at + n + 1; }
                matched += more;
                for place in &mut all[k + 1 + more..matched] { *place += after - before; }
            } else if after < before {
                let less = (before - after).min(matched - k - 1);
                all.copy_within(k + 1 + less..matched, k + 1);
                matched -= less;
                for place in &mut all[k + 1..matched] { *place = place.saturating_sub(before - after).max(at); }
            }
        }
        self.depth -= 1;
        (self.flags, self.set) = kept;
        Some((all[matched - 1] + 1).min(self.items.len()))
    }

    // ---- GSUB ------------------------------------------------------------------------------------

    fn put(&mut self, i: usize, glyph: u16, guess: Option<u8>) {
        let kinds = self.kinds;
        let it = &mut self.items[i];
        it.glyph = glyph;
        it.flags = it.flags & !flag::HIDDEN | flag::SUBSTITUTED;
        let class = guess.unwrap_or(it.class);
        kinds.settle(it, class);
    }

    fn substitute(&mut self, s: Data<'a>, kind: u8, i: usize) -> Option<usize> {
        let glyph = self.items[i].glyph;
        match kind {
            1 => {
                let place = covered(s.link16(2)?, glyph)?;
                let new = match s.u16(0)? {
                    1 => glyph.wrapping_add(s.u16(4)?),
                    2 => s.u16(6 + place * 2).filter(|_| place < usize::from(s.u16(4).unwrap_or(0)))?,
                    _ => return None,
                };
                self.put(i, new, None);
                Some(i + 1)
            }
            2 => {
                let place = covered(s.link16(2)?, glyph)?;
                let list = s.link16(6 + place * 2).filter(|_| place < usize::from(s.u16(4).unwrap_or(0)))?;
                let count = usize::from(list.u16(0)?);
                if count == 0 {
                    self.items.remove(i);
                    return Some(i);
                }
                if self.items.len() + count > self.longest {
                    return None;
                }
                let plain = self.items[i];
                if count > 1 {
                    self.items.splice(i + 1..i + 1, core::iter::repeat(plain).take(count - 1));
                }
                let id = if count > 1 && plain.class != class::MARK { self.ligature() } else { plain.ligature };
                for k in 0..count {
                    self.put(i + k, list.u16(2 + k * 2)?, if plain.class == class::LIGATURE { Some(class::BASE) } else { None });
                    if count > 1 {
                        let it = &mut self.items[i + k];
                        it.flags |= flag::MULTIPLIED;
                        if plain.class != class::MARK { (it.ligature, it.part, it.parts) = (id, 0, 0); }
                    }
                }
                Some(i + count)
            }
            3 => {
                let place = covered(s.link16(2)?, glyph)?;
                let list = s.link16(6 + place * 2).filter(|_| place < usize::from(s.u16(4).unwrap_or(0)))?;
                let new = list.u16(2 * usize::from(self.choice)).filter(|_| self.choice >= 1 && self.choice <= list.u16(0).unwrap_or(0))?;
                self.put(i, new, None);
                Some(i + 1)
            }
            4 => {
                let place = covered(s.link16(2)?, glyph)?;
                let set = s.link16(6 + place * 2).filter(|_| place < usize::from(s.u16(4).unwrap_or(0)))?;
                for k in 0..usize::from(set.u16(0)?) {
                    self.left = self.left.checked_sub(1)?;
                    let l = set.link16(2 + k * 2)?;
                    let count = usize::from(l.u16(2)?);
                    if count == 1 {
                        self.put(i, l.u16(0)?, None);
                        return Some(i + 1);
                    }
                    if let Some(all) = self.inputs(i, count, |k, g| Some(l.u16(2 + k * 2)? == g)) {
                        return Some(self.ligate(&all[..count], l.u16(0)?));
                    }
                }
                None
            }
            5 => self.context(s, i),
            6 => self.chain(s, i),
            _ => None,
        }
    }
    fn ligature(&mut self) -> u8 {
        self.ligatures = self.ligatures % 255 + 1;
        self.ligatures
    }

    /// Make the items at `all` one.
    fn ligate(&mut self, all: &[usize], glyph: u16) -> usize {
        let (first, last) = (all[0], all[all.len() - 1]);
        let marks = all.iter().all(|&i| self.items[i].class == class::MARK);
        // A letter with marks that become part of it stays the letter that it was for the marks that follow.
        let letter = !marks && all[1..].iter().all(|&i| self.items[i].class == class::MARK);
        let cluster = self.items[first..=last].iter().map(|i| i.cluster).min().unwrap_or(0);
        let id = if marks || letter { self.items[first].ligature } else { self.ligature() };
        let (mut before, mut held) = (0u8, self.items[first]);
        let size = |it: &Item| if it.class == class::LIGATURE && it.parts > 0 { it.parts } else { 1 };
        let mut k = 0;
        // Marks between and after the parts are on the part before them.
        let mut i = first;
        while i < self.items.len() {
            let it = self.items[i];
            if k < all.len() && i == all[k] {
                if k > 0 { before = before.saturating_add(size(&held)); }
                held = it;
                k += 1;
            } else if !(marks || letter) {
                let on = it.ligature != 0 && it.part != 0 && it.ligature == held.ligature;
                if i > last && (it.class != class::MARK || held.ligature == 0 || !on) {
                    break;
                }
                if it.class == class::MARK {
                    let part = if on { it.part.min(size(&held)) } else { size(&held) };
                    (self.items[i].ligature, self.items[i].part) = (id, before.saturating_add(part));
                }
            } else if i > last {
                break;
            }
            if i <= last { self.items[i].cluster = cluster; }
            i += 1;
        }
        let parts = before.saturating_add(size(&held));
        self.put(first, glyph, Some(if marks { class::MARK } else if letter { self.items[first].class } else { class::LIGATURE }));
        let it = &mut self.items[first];
        it.flags |= flag::LIGATED;
        it.flags &= !flag::MULTIPLIED;
        if !marks && !letter { (it.ligature, it.part, it.parts) = (id, 0, parts); }
        for &i in all[1..].iter().rev() {
            self.items.remove(i);
        }
        last + 2 - all.len()
    }

    /// A rule that goes over the text from its end, and looks at what is around one glyph.
    fn reverse(&mut self, l: &'a Lookup, i: usize) -> Option<()> {
        let glyph = self.items[i].glyph;
        l.rules.iter().filter(|r| r.kind == 8 && r.first.may(glyph)).find_map(|r| {
            let s = self.d.from(r.at as usize)?;
            let place = covered(s.link16(2)?, glyph)?;
            let before = usize::from(s.u16(4)?);
            let next = 6 + before * 2;
            let after = usize::from(s.u16(next)?);
            let seen = |d: Data, g| covered(d, g).is_some();
            self.around(i, i, before, after, |k, g| Some(seen(s.link16(6 + k * 2)?, g)), |k, g| Some(seen(s.link16(next + 2 + k * 2)?, g)))?;
            let list = next + 2 + after * 2;
            let new = s.u16(list + 2 + place * 2).filter(|_| place < usize::from(s.u16(list).unwrap_or(0)))?;
            self.put(i, new, None);
            Some(())
        })
    }

    // ---- GPOS ------------------------------------------------------------------------------------

    /// What a device table adds. Those for sizes in pixels are for hinted text, and add nothing here.
    fn device(&self, s: Data, at: usize) -> f32 {
        let find = || {
            let d = s.link16(at)?;
            if d.u16(4)? != 0x8000 { return None; }
            vary::delta(self.kinds.store?, d.u16(0)?, d.u16(2)?, self.place)
        };
        if self.place.is_empty() { 0.0 } else { find().unwrap_or(0.0) }
    }
    /// Move a glyph by the value at `at` of `s`. Offsets in it are from `s`.
    fn value(&mut self, s: Data, mut at: usize, format: u16, i: usize) -> Option<()> {
        for bit in 0..8u16 {
            if format >> bit & 1 == 0 {
                continue;
            }
            let v = if bit < 4 { s.i16(at)?.into() } else { self.device(s, at) };
            at += 2;
            let p = &mut self.places[i];
            match bit % 4 {
                0 => p.x += v,
                1 => p.y += v,
                2 => p.advance += v,
                _ => {}
            }
        }
        Some(())
    }
    /// A point of a glyph that others are put on.
    fn anchor(&self, s: Data, at: usize) -> Option<[f32; 2]> {
        let a = s.link16(at)?;
        let (x, y) = (f32::from(a.i16(2)?), f32::from(a.i16(4)?));
        Some(if a.u16(0)? == 3 { [x + self.device(a, 6), y + self.device(a, 8)] } else { [x, y] })
    }

    fn position(&mut self, s: Data<'a>, kind: u8, i: usize) -> Option<usize> {
        let glyph = self.items[i].glyph;
        let syllable = self.items[i].syllable;
        match kind {
            1 => {
                let place = covered(s.link16(2)?, glyph)?;
                let format = s.u16(4)?;
                let size = 2 * (format & 0xff).count_ones() as usize;
                let at = match s.u16(0)? {
                    1 => 6,
                    2 if place < usize::from(s.u16(6)?) => 8 + place * size,
                    _ => return None,
                };
                self.value(s, at, format, i)?;
                Some(i + 1)
            }
            2 => {
                let place = covered(s.link16(2)?, glyph)?;
                let j = self.next(i, false, false, u32::MAX, syllable, |_| true).and_then(|j| if self.items[j].flags & (flag::HIDDEN | flag::NON_JOINER) == flag::HIDDEN { self.next_seen(j) } else { Some(j) })?;
                let second = self.items[j].glyph;
                let (one, two) = (s.u16(4)?, s.u16(6)?);
                let size = |f: u16| 2 * (f & 0xff).count_ones() as usize;
                let (from, at) = match s.u16(0)? {
                    1 => {
                        let set = s.link16(10 + place * 2).filter(|_| place < usize::from(s.u16(8).unwrap_or(0)))?;
                        let each = 2 + size(one) + size(two);
                        let k = search(set.u16(0)?.into(), |k| Some(set.u16(2 + k * each)?.cmp(&second)))?;
                        (set, 4 + k * each)
                    }
                    2 => {
                        let (a, b) = (usize::from(class_of(s.link16(8)?, glyph)), usize::from(class_of(s.link16(10)?, second)));
                        let (rows, columns) = (usize::from(s.u16(12)?), usize::from(s.u16(14)?));
                        if a >= rows || b >= columns { return None; }
                        (s, 16 + (a * columns + b) * (size(one) + size(two)))
                    }
                    _ => return None,
                };
                self.value(from, at, one, i)?;
                self.value(from, at + size(one), two, j)?;
                Some(if two != 0 { j + 1 } else { j })
            }
            3 => {
                let list = s.link16(2)?;
                let point = |which: usize, g: u16| self.anchor(s, 6 + covered(list, g)? * 4 + which * 2);
                let entry = point(0, glyph)?;
                let j = self.previous(i, syllable)?;
                let exit = point(1, self.items[j].glyph)?;
                if self.backward {
                    let by = exit[0] + self.places[j].x;
                    self.places[j].advance -= by;
                    self.places[j].x -= by;
                    self.places[i].advance = entry[0] + self.places[i].x;
                } else {
                    self.places[j].advance = exit[0] + self.places[j].x;
                    let by = entry[0] + self.places[i].x;
                    self.places[i].advance -= by;
                    self.places[i].x -= by;
                }
                // The flag says that the last glyph is the one on the baseline.
                let (child, parent, y) = if self.flags & 1 != 0 { (j, i, entry[1] - exit[1]) } else { (i, j, exit[1] - entry[1]) };
                let p = &mut self.places[child];
                (p.y, p.to, p.kind) = (y, parent as i32 - child as i32, CURSIVE);
                // A chain that came the other way ends here.
                if self.places[parent].kind == CURSIVE && parent as i32 + self.places[parent].to == child as i32 {
                    self.places[parent].kind = 0;
                }
                Some(i + 1)
            }
            4 | 5 => {
                let place = covered(s.link16(2)?, glyph)?;
                let kept = core::mem::replace(&mut self.flags, 8);
                let near = self.previous(i, syllable)?;
                self.flags = kept;
                let mut j = near;
                // Of several glyphs that one became, the first has the marks.
                while j > 0 && self.items[j].flags & self.items[j - 1].flags & flag::MULTIPLIED != 0 && self.items[j - 1].ligature == self.items[j].ligature && self.items[j - 1].class != class::MARK { j -= 1; }
                let bases = s.link16(4)?;
                let (j, on) = covered(bases, self.items[j].glyph).map(|on| (j, on)).or_else(|| Some((near, covered(bases, self.items[near].glyph)?)))?;
                let base = self.items[j];
                let (classes, marks, bases) = (usize::from(s.u16(6)?), s.link16(8)?, s.link16(10)?);
                let class = usize::from(marks.u16(2 + place * 4).filter(|_| place < usize::from(marks.u16(0).unwrap_or(0)))?);
                if class >= classes || on >= usize::from(bases.u16(0)?) {
                    return None;
                }
                let to = if kind == 4 {
                    self.anchor(bases, 2 + (on * classes + class) * 2)?
                } else {
                    let l = bases.link16(2 + on * 2)?;
                    let count = usize::from(l.u16(0)?);
                    let mark = self.items[i];
                    let part = if base.ligature != 0 && mark.ligature == base.ligature && mark.part > 0 { usize::from(mark.part).min(count) } else { count };
                    self.anchor(l, 2 + (part.checked_sub(1)? * classes + class) * 2)?
                };
                self.attach(i, j, to, self.anchor(marks, 4 + place * 4)?)
            }
            6 => {
                let place = covered(s.link16(2)?, glyph)?;
                let kept = self.flags;
                self.flags &= !14;
                let j = self.previous(i, syllable);
                self.flags = kept;
                let j = j?;
                let (mark, below) = (self.items[i], self.items[j]);
                if below.class != class::MARK || mark.part != below.part && (mark.part == 0 || below.part == 0 || mark.ligature == below.ligature) && mark.ligature != 0 && below.ligature != 0 {
                    return None;
                }
                let on = covered(s.link16(4)?, below.glyph)?;
                let (classes, marks, bases) = (usize::from(s.u16(6)?), s.link16(8)?, s.link16(10)?);
                let class = usize::from(marks.u16(2 + place * 4).filter(|_| place < usize::from(marks.u16(0).unwrap_or(0)))?);
                if class >= classes || on >= usize::from(bases.u16(0)?) {
                    return None;
                }
                let to = self.anchor(bases, 2 + (on * classes + class) * 2)?;
                self.attach(i, j, to, self.anchor(marks, 4 + place * 4)?)
            }
            7 => self.context(s, i),
            8 => self.chain(s, i),
            _ => None,
        }
    }
    fn next_seen(&self, mut i: usize) -> Option<usize> {
        loop {
            i += 1;
            let it = self.items.get(i)?;
            if !self.ignored(it) && it.flags & (flag::HIDDEN | flag::NON_JOINER) != flag::HIDDEN {
                return Some(i);
            }
        }
    }
    fn previous(&self, mut i: usize, syllable: u16) -> Option<usize> {
        loop {
            i = i.checked_sub(1)?;
            let it = &self.items[i];
            if self.by_syllable && it.syllable != syllable {
                return None;
            }
            if !self.ignored(it) && it.flags & (flag::HIDDEN | flag::NON_JOINER) != flag::HIDDEN {
                return Some(i);
            }
        }
    }
    fn attach(&mut self, i: usize, j: usize, to: [f32; 2], from: [f32; 2]) -> Option<usize> {
        let p = &mut self.places[i];
        (p.x, p.y, p.to, p.kind) = (to[0] - from[0], to[1] - from[1], j as i32 - i as i32, MARK);
        Some(i + 1)
    }
}

/// Make the places of attached glyphs count from the pen, when every rule is done.
pub(crate) fn resolve(places: &mut [Place], backward: bool) {
    // Every attached glyph waits for the one that it is on. Marks are after it, and a cursive one may be before.
    let count = places.len();
    let mut done: Vec<bool> = places.iter().map(|p| p.kind == 0).collect();
    let mut chain = Vec::new();
    for i in 0..count {
        let mut at = i;
        while !done[at] {
            chain.push(at);
            done[at] = true;
            let to = at as i64 + i64::from(places[at].to);
            match usize::try_from(to) {
                Ok(to) if to < count => at = to,
                _ => break,
            }
        }
        while let Some(at) = chain.pop() {
            let to = (at as i64 + i64::from(places[at].to)) as usize;
            let Some(&on) = places.get(to) else { continue };
            places[at].y += on.y;
            if places[at].kind == MARK && to != at {
                let sum = |from: usize, to: usize| places[from..to].iter().map(|p| p.advance).sum::<f32>();
                let between = match (to < at, backward) {
                    (true, true) => sum(to + 1, at + 1),
                    (true, false) => -sum(to, at),
                    (false, true) => -sum(at + 1, to + 1),
                    (false, false) => sum(at, to),
                };
                places[at].x += on.x + between;
            }
        }
    }
}
