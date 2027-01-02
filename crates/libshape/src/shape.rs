//! From characters to glyphs in their places.

use alloc::collections::BTreeMap;
use alloc::vec::Vec;
use core::ops::Range;

use crate::data::Budget;
use crate::face::Face;
use crate::layout::{self, class, flag, Features, Item, Joiners, Kinds, Place, Work};
use crate::unicode::{self, gc, joining, syllabic, Script};
use crate::{aat, clusters, indic, Tag};

/// A glyph of shaped text. Its numbers are in the font's units.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Glyph {
    pub id: u16,
    /// The byte of the text at which the first character begins that it stands for. Glyphs of one cluster have the same.
    pub cluster: u32,
    /// How far the pen moves after it.
    pub advance: f32,
    /// How far from the pen it is drawn.
    pub x: f32,
    pub y: f32,
}

/// A feature of the font that is switched on or off, for a part of the text or all of it.
#[derive(Clone, Debug, PartialEq)]
pub struct Feature {
    pub tag: Tag,
    /// 0 is off. Of a feature with several alternatives it is the one that is taken, from 1.
    pub value: u16,
    pub range: Range<usize>,
}
impl Feature {
    pub const fn new(tag: &Tag, value: u16) -> Self {
        Self { tag: *tag, value, range: 0..usize::MAX }
    }
}

/// The bits of a mask: features that are not for every glyph.
pub(crate) mod bit {
    pub const ALL: u32 = 1;
    pub const ISOL: u32 = 1 << 1;
    pub const FINA: u32 = 1 << 2;
    pub const MEDI: u32 = 1 << 3;
    pub const INIT: u32 = 1 << 4;
    pub const FIN2: u32 = 1 << 5;
    pub const FIN3: u32 = 1 << 6;
    pub const MED2: u32 = 1 << 7;
    pub const RPHF: u32 = 1 << 8;
    pub const PREF: u32 = 1 << 9;
    pub const BLWF: u32 = 1 << 10;
    pub const ABVF: u32 = 1 << 11;
    pub const HALF: u32 = 1 << 12;
    pub const PSTF: u32 = 1 << 13;
    pub const CFAR: u32 = 1 << 14;
    pub const LJMO: u32 = 1 << 15;
    pub const VJMO: u32 = 1 << 16;
    pub const TJMO: u32 = 1 << 17;
    /// The first of those that are for features of the caller.
    pub const OWN: u32 = 1 << 18;
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Engine {
    Plain,
    Hebrew,
    Thai,
    Hangul,
    Arabic,
    Indic(indic::Script),
    Khmer,
    Myanmar,
    Universal,
}
impl PartialEq for indic::Script {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

/// What is done after the lookups of a stage.
#[derive(Clone, Copy, PartialEq)]
enum Then {
    Nothing,
    Initial,
    Final,
    Reph,
    Pref,
    Reorder,
}
struct Stage {
    lookups: Vec<(u16, u32, u16)>,
    by_syllable: bool,
    joiners: Joiners,
    then: Then,
}

/// How a font shapes the text of one script and language. It is made once, and then used for any number of texts.
pub struct Plan {
    pub(crate) face: Face,
    script: Script,
    backward: bool,
    engine: Engine,
    /// The font follows the older of its script's two specifications.
    pub(crate) old: bool,
    forms: Vec<(u32, Vec<u16>)>,
    stages: Vec<Stage>,
    positions: Vec<(u16, u32, u16)>,
    /// The features of the caller that are not for the whole text: the range, and the bit to set or to clear.
    ranged: Vec<(Range<usize>, u32, bool)>,
    /// What is set for every glyph at first.
    first: u32,
    kern: bool,
    marks: bool,
    /// The font says nothing about where marks go, so they are put on their letters here.
    lifts: bool,
    rows: Option<aat::Plan>,
    /// How much of each of the font's regions of variation is in the face, for the old table of kerning.
    shares: Vec<f32>,
}

/// The longest text that is shaped at once. A longer one is cut at a space, or between two letters where it has none.
const PIECE: usize = 1024;
/// The last place up to `cut` where neither a mark nor a letter that is joined by a virama or a joiner comes next.
fn between_letters(text: &str, from: usize, cut: usize) -> usize {
    let mut at = cut;
    while let (Some(last), Some(next)) = (text[..at].chars().next_back(), text[at..].chars().next()) {
        let joins = |c: char| matches!(c, '\u{200c}' | '\u{200d}');
        if !(unicode::of(next.into()).is_mark() || joins(next) || joins(last) || unicode::of(last.into()).class() == 9) { return at; }
        at -= last.len_utf8();
        if at <= from { break; }
    }
    cut
}
/// What may be done to make a plan, and to shape one piece of text: so much for the piece and for each of its characters, up
/// to a limit. When it is spent, the text is drawn without the rules that were not reached. The system fonts that want most
/// take 11,000 for a character.
const MAKING: u32 = 4_000_000;
const SHAPING: u32 = 2_000_000;
const EACH: u32 = 16_000;
const MOST: u32 = 7_000_000;

const ON: [&Tag; 6] = [b"rlig", b"rclt", b"calt", b"clig", b"liga", b"mset"];
const PLACES: [&Tag; 8] = [b"abvm", b"blwm", b"curs", b"dist", b"kern", b"mark", b"mkmk", b"palt"];

impl Plan {
    /// `language` is a tag of OpenType, as `URD `. What the caller asks for in `features` comes before what is on or off by itself.
    pub fn new(face: &Face, script: Script, language: Option<Tag>, backward: bool, features: &[Feature]) -> Self {
        crate::guarded(|| Self::made(face, script, language, backward, features)).unwrap_or_else(|| Self::plain(face, script, backward))
    }
    /// One that gives each character its glyph, and does nothing else.
    fn plain(face: &Face, script: Script, backward: bool) -> Self {
        Self {
            face: face.clone(), script, backward, engine: Engine::Plain, old: false, forms: Vec::new(), stages: Vec::new(), positions: Vec::new(), ranged: Vec::new(), first: bit::ALL, kern: false, marks: false, lifts: false, rows: None, shares: Vec::new(),
        }
    }
    fn made(face: &Face, script: Script, language: Option<Tag>, backward: bool, features: &[Feature]) -> Self {
        let name = script.name();
        let tags = tags(&name);
        let budget = Budget::new(MAKING);
        let gsub = layout::features(face.table(b"GSUB", &budget), &tags, language, face.place());
        let gpos = layout::features(face.table(b"GPOS", &budget), &tags, language, face.place());
        let chosen = gsub.script;
        let fallback = chosen.is_none_or(|t| t == *b"DFLT" || t == *b"dflt" || t == *b"latn");
        let engine = match &name {
            b"Hebr" => Engine::Hebrew,
            b"Thai" | b"Laoo" => Engine::Thai,
            b"Hang" => Engine::Hangul,
            b"Arab" | b"Syrc" => Engine::Arabic,
            b"Khmr" => Engine::Khmer,
            b"Mymr" if chosen != Some(*b"mymr") && !fallback => Engine::Myanmar,
            b"Mymr" => Engine::Plain,
            _ => match indic::script(&name) {
                // A font that does not know the script gets no reordering, which it would have no glyphs for.
                Some(_) if fallback => Engine::Plain,
                Some(s) => Engine::Indic(s),
                None if fallback && !joins(&name) => Engine::Plain,
                None if universal(&name) => Engine::Universal,
                None => Engine::Plain,
            },
        };
        let old = matches!(engine, Engine::Indic(_)) && chosen.is_some_and(|t| t[3] != b'2' && t[3] != b'3');
        let mut made = Self { engine, old, kern: true, ..Self::plain(face, script, backward) };
        made.stage_all(&gsub, &gpos, features);
        // A font with Apple's tables was made for them: where it has rules of OpenType too, they say less. Places are from
        // `kerx`, or else from the rules.
        if face.has(b"morx") {
            made.rows = Some(aat::Plan::new(face, &budget, features));
            made.engine = Engine::Plain;
            if face.has(b"kerx") { made.positions.clear(); }
            made.stages.clear();
        }
        if made.kern && made.rows.is_none() { made.shares = aat::shares(face, &budget); }
        made.lifts = !made.marks && matches!(&name, b"Latn" | b"Grek" | b"Cyrl" | b"Armn" | b"Geor" | b"Hebr" | b"Zyyy") && !(made.rows.is_some() && (face.has(b"kerx") || name == *b"Hebr"));
        made
    }
    /// The direction in which the text of this plan runs.
    pub fn is_backward(&self) -> bool {
        self.backward
    }
    pub fn face(&self) -> &Face {
        &self.face
    }
    pub fn script(&self) -> Script {
        self.script
    }

    fn stage_all(&mut self, gsub: &Features, gpos: &Features, features: &[Feature]) {
        // The caller's own, each with a bit when it is not for all of the text.
        let (mut own, mut next): (Vec<(Tag, u32, u16)>, u32) = (Vec::new(), bit::OWN);
        let mut off: Vec<Tag> = Vec::new();
        for f in features {
            let whole = f.range.start == 0 && f.range.end == usize::MAX;
            own.retain(|o| !(whole && o.0 == f.tag));
            if whole {
                if f.value == 0 { off.push(f.tag); } else { off.retain(|t| *t != f.tag); own.push((f.tag, bit::ALL, f.value)); }
            } else if next != 0 {
                let standard = ON.iter().chain(&PLACES).any(|t| **t == f.tag) && !off.contains(&f.tag) || own.iter().any(|o| o.0 == f.tag && o.1 == bit::ALL);
                let bit = next;
                next <<= 1;
                if f.value == 0 {
                    // Off for a part of what has it: its bit is set everywhere else.
                    if standard {
                        own.retain(|o| o.0 != f.tag);
                        own.push((f.tag, bit, 1));
                        self.first |= bit;
                        self.ranged.push((f.range.clone(), bit, false));
                        off.push(f.tag);
                    }
                } else {
                    own.push((f.tag, bit, f.value));
                    self.ranged.push((f.range.clone(), bit, true));
                }
            }
        }
        let have = |list: &Features, tag: &Tag| -> Vec<u16> { list.all.iter().filter(|f| f.0 == *tag).flat_map(|f| f.1.iter().copied()).collect() };
        let collect = |list: &Features, tags: &[(&Tag, u32)], with_own: bool, required: bool| {
            let mut all: BTreeMap<u16, (u32, u16)> = BTreeMap::new();
            let mut add = |lookups: &[u16], mask: u32, choice: u16| {
                for &l in lookups { // each was read
                    let a = all.entry(l).or_insert((0, choice));
                    *a = (a.0 | mask, a.1.max(choice));
                }
            };
            if required { add(&list.required, bit::ALL, 1); }
            for (tag, mask) in tags {
                let given = own.iter().any(|o| o.0 == **tag && o.1 == bit::ALL);
                if !off.contains(tag) && !(with_own && given) { add(&have(list, tag), *mask, 1); }
            }
            if with_own {
                for (tag, mask, choice) in &own { add(&have(list, tag), *mask, *choice); }
            }
            all.into_iter().map(|(l, (mask, choice))| (l, mask, choice)).collect::<Vec<(u16, u32, u16)>>()
        };

        const A: u32 = bit::ALL;
        let on: Vec<(&Tag, u32)> = ON.iter().map(|t| (*t, A)).collect();
        let with = |more: &[&'static Tag]| -> Vec<(&Tag, u32)> { on.iter().copied().chain(more.iter().map(|t| (*t, A))).collect() };
        let way: [&Tag; 2] = if self.backward { [b"rtla", b"rtlm"] } else { [b"ltra", b"ltrm"] };
        let mut stages: Vec<Stage> = Vec::new();
        let mut push = |tags: &[(&Tag, u32)], last: bool, by_syllable: bool, joiners: Joiners, then: Then, required: bool| {
            let lookups = collect(gsub, tags, last, required);
            if !lookups.is_empty() || then != Then::Nothing { stages.push(Stage { lookups, by_syllable, joiners, then }); }
        };
        use Joiners::{Keep, Pass};
        use Then::Nothing;
        push(&[(b"rvrn", A)], false, false, Pass, Nothing, false);
        match self.engine {
            Engine::Plain | Engine::Hebrew | Engine::Thai => {
                let mut tags = with(&[b"locl", b"ccmp"]);
                tags.extend(way.iter().map(|t| (*t, A)));
                push(&tags, true, false, Pass, Nothing, true);
            }
            Engine::Hangul => {
                push(&[(b"locl", A), (b"ccmp", A)], false, false, Pass, Nothing, true);
                push(&[(b"ljmo", bit::LJMO), (b"vjmo", bit::VJMO), (b"tjmo", bit::TJMO)], false, false, Pass, Nothing, false);
                let tags: Vec<_> = on.iter().copied().filter(|t| t.0 != b"calt").collect();
                push(&tags, true, false, Pass, Nothing, false);
            }
            Engine::Arabic => {
                let mut tags = alloc::vec![(b"locl", A), (b"ccmp", A)];
                tags.extend(way.iter().map(|t| (*t, A)));
                push(&tags, false, false, Pass, Nothing, true);
                for (tag, mask) in [(b"isol", bit::ISOL), (b"fina", bit::FINA), (b"fin2", bit::FIN2), (b"fin3", bit::FIN3), (b"medi", bit::MEDI), (b"med2", bit::MED2), (b"init", bit::INIT)] {
                    push(&[(tag, mask)], false, false, Pass, Nothing, false);
                }
                push(&[(b"rlig", A)], false, false, Pass, Nothing, false);
                push(&[(b"rclt", A), (b"calt", A)], false, false, Pass, Nothing, false);
                push(&[(b"liga", A), (b"clig", A), (b"mset", A)], true, false, Pass, Nothing, false);
            }
            Engine::Indic(_) => {
                push(&[(b"locl", A), (b"ccmp", A)], false, true, Keep, Then::Initial, true);
                for (tag, mask) in [(b"nukt", A), (b"akhn", A), (b"rphf", bit::RPHF), (b"rkrf", A), (b"pref", bit::PREF), (b"blwf", bit::BLWF), (b"abvf", bit::ABVF), (b"half", bit::HALF), (b"pstf", bit::PSTF), (b"vatu", A)] {
                    push(&[(tag, mask)], false, true, Keep, Nothing, false);
                }
                push(&[(b"cjct", A)], false, true, Keep, Then::Final, false);
                let mut tags = with(&[b"pres", b"abvs", b"blws", b"psts", b"haln"]);
                tags.push((b"init", bit::INIT));
                push(&tags, true, true, Keep, Nothing, false);
            }
            Engine::Khmer => {
                push(&[(b"locl", A), (b"ccmp", A)], false, true, Keep, Then::Initial, true);
                push(&[(b"pref", bit::PREF), (b"blwf", bit::BLWF), (b"abvf", bit::ABVF), (b"pstf", bit::PSTF), (b"cfar", bit::CFAR)], false, true, Keep, Nothing, false);
                push(&with(&[b"pres", b"abvs", b"blws", b"psts"]), true, false, Keep, Nothing, false);
            }
            Engine::Myanmar => {
                push(&[(b"locl", A), (b"ccmp", A)], false, true, Keep, Then::Initial, true);
                for tag in [b"rphf", b"pref", b"blwf", b"pstf"] { push(&[(tag, A)], false, true, Keep, Nothing, false); }
                push(&with(&[b"pres", b"abvs", b"blws", b"psts"]), true, false, Keep, Nothing, false);
            }
            Engine::Universal => {
                push(&[(b"locl", A), (b"ccmp", A), (b"nukt", A), (b"akhn", A)], false, true, Keep, Nothing, true);
                push(&[(b"rphf", bit::RPHF)], false, true, Keep, Then::Reph, false);
                push(&[(b"pref", bit::PREF)], false, true, Keep, Then::Pref, false);
                push(&[(b"rkrf", A), (b"abvf", A), (b"blwf", A), (b"half", A), (b"pstf", A), (b"vatu", A), (b"cjct", A)], false, true, Keep, Then::Reorder, false);
                push(&[(b"isol", bit::ISOL), (b"init", bit::INIT), (b"medi", bit::MEDI), (b"fina", bit::FINA)], false, false, Pass, Nothing, false);
                push(&with(&[b"pres", b"abvs", b"blws", b"psts", b"haln"]), true, false, Pass, Nothing, false);
            }
        }
        let places: Vec<(&Tag, u32)> = PLACES[..7].iter().map(|t| (*t, A)).collect();
        self.positions = collect(gpos, &places, true, true);
        self.stages = stages;
        for (tag, mask) in [(b"rphf", bit::RPHF), (b"pref", bit::PREF), (b"blwf", bit::BLWF), (b"pstf", bit::PSTF), (b"init", bit::INIT)] {
            let lookups = have(gsub, tag);
            if !lookups.is_empty() { self.forms.push((mask, lookups)); }
        }
        // The old table of kerning is for fonts without rules for it.
        self.kern = have(gpos, b"kern").is_empty() && !off.contains(b"kern") && self.face.has(b"kern");
        self.marks = !have(gpos, b"mark").is_empty() || !have(gpos, b"abvm").is_empty();
    }

    pub(crate) fn has(&self, mask: u32) -> bool {
        self.forms.iter().any(|f| f.0 == mask)
    }
    /// Would the feature make one glyph of these?
    pub(crate) fn would(&self, budget: &Budget, mask: u32, glyphs: &[u16]) -> bool {
        let Some((_, lookups)) = self.forms.iter().find(|f| f.0 == mask) else { return false };
        let mut items: Vec<Item> = glyphs.iter().map(|&glyph| Item { glyph, mask: bit::ALL, ..Item::default() }).collect();
        let kinds = self.kinds(budget);
        for it in &mut items { kinds.settle(it, class::BASE); }
        let mut places = Vec::new();
        budget.each(lookups).any(|&l| {
            let mut now = items.clone();
            let mut work = Work::new(self.face.table(b"GSUB", budget), &self.face.file.gsub, kinds, &mut now, &mut places, false, self.face.place(), false);
            work.over(l, bit::ALL);
            now.len() < items.len()
        })
    }
    fn kinds<'a>(&'a self, budget: &'a Budget) -> Kinds<'a> {
        Kinds::read(self.face.table(b"GDEF", budget))
    }

    /// Shape `text`, and add its glyphs to `out` in the order in which they are drawn, from the left.
    pub fn shape(&self, text: &str, out: &mut Vec<Glyph>) {
        let first = out.len();
        let mut from = 0;
        while from < text.len() {
            let mut to = text.len();
            if to - from > PIECE {
                let mut cut = from + PIECE;
                while !text.is_char_boundary(cut) { cut -= 1; }
                to = text[from..cut].rfind(' ').map_or_else(|| between_letters(text, from + PIECE / 2, cut), |i| from + i + 1);
            }
            let done = out.len();
            if crate::guarded(|| self.piece(text, from..to, out)).is_none() {
                // The box that stands for a missing glyph, for each character.
                out.truncate(done);
                let advance = self.face.units() / 2.0;
                out.extend(text[from..to].char_indices().map(|(i, _)| Glyph { id: 0, cluster: (from + i) as u32, advance, x: 0.0, y: 0.0 }));
            }
            from = to;
        }
        if self.backward { out[first..].reverse(); }
    }

    fn piece(&self, text: &str, range: Range<usize>, out: &mut Vec<Glyph>) {
        let mut items = self.characters(text, range.clone());
        if items.is_empty() { return; }
        let budget = &Budget::new((SHAPING + EACH * items.len() as u32).min(MOST));
        for (r, bit, set) in &self.ranged {
            for it in items.iter_mut().filter(|it| r.contains(&(it.cluster as usize))) { if *set { it.mask |= bit } else { it.mask &= !bit } }
        }
        let kinds = self.kinds(budget);
        for it in &mut items { kinds.settle(it, guess(it.c)); }
        let word = text[..range.start].chars().next_back().is_none_or(|c| !c.is_alphanumeric());
        self.prepare(&mut items);

        let mut places = Vec::new();
        let mut ligatures = 0;
        if let Some(rows) = &self.rows { rows.substitute(&self.face, budget, &kinds, &mut items, self.backward); }
        for stage in &self.stages {
            if !stage.lookups.is_empty() {
                if matches!(stage.then, Then::Reph | Then::Pref) { for it in &mut items { it.flags &= !flag::SUBSTITUTED; } }
                let mut work = Work::new(self.face.table(b"GSUB", budget), &self.face.file.gsub, kinds, &mut items, &mut places, false, self.face.place(), self.backward);
                (work.by_syllable, work.joiners, work.ligatures) = (stage.by_syllable, stage.joiners, ligatures);
                for &(l, mask, choice) in &stage.lookups {
                    work.choice = choice;
                    work.over(l, mask);
                }
                ligatures = work.ligatures;
            }
            if stage.then != Then::Nothing { self.between(&mut items, budget, stage.then, word); }
        }

        // What a variation makes of a glyph's width may be much work, and a glyph is there more than once.
        let mut known: BTreeMap<u16, f32> = BTreeMap::new();
        let plain = self.face.place().is_empty();
        let mut advance = |glyph: u16| if plain { self.face.advance(glyph) } else { *known.entry(glyph).or_insert_with(|| self.face.pen(glyph, budget)) };
        places.extend(items.iter().map(|it| Place { advance: if it.flags & flag::HIDDEN != 0 { 0.0 } else { self.space(it).unwrap_or_else(|| advance(it.glyph)) }, ..Place::default() }));
        // A mark takes no room of its own, but for the scripts whose fonts give some a width on purpose.
        let keep = matches!(self.engine, Engine::Indic(_) | Engine::Khmer) || self.rows.is_some();
        if !keep {
            for (it, p) in items.iter().zip(&mut places) {
                if it.class == class::MARK {
                    if !self.marks { p.x -= if self.backward { 0.0 } else { p.advance }; }
                    p.advance = 0.0;
                }
            }
        }
        if !self.positions.is_empty() {
            let mut work = Work::new(self.face.table(b"GPOS", budget), &self.face.file.gpos, kinds, &mut items, &mut places, true, self.face.place(), self.backward);
            for &(l, mask, _) in &self.positions { work.over(l, mask); }
        }
        if let Some(rows) = self.rows.as_ref().filter(|_| self.positions.is_empty()) {
            rows.position(&self.face, budget, &items, &mut places, self.backward);
        } else if self.kern {
            aat::kern(&self.face, budget, &self.shares, &items, &mut places, self.backward);
        }
        layout::resolve(&mut places, self.backward);
        if self.lifts { self.lift(budget, &items, &mut places); }
        out.extend(items.iter().zip(&places).filter(|(it, _)| it.flags & flag::HIDDEN == 0).map(|(it, p)| Glyph { id: it.glyph, cluster: it.cluster, advance: p.advance, x: p.x, y: p.y }));
    }

    /// Put each mark in the middle above its letter or below it, clear of it and of the marks before.
    fn lift(&self, budget: &Budget, items: &[Item], places: &mut [Place]) {
        let gap = self.face.units() * 0.0923;
        // The letter, the room that it and its marks take, and how far the pen has come since.
        let (mut on, mut room, mut pen) = (None::<usize>, None::<[f32; 4]>, 0.0f32);
        for i in 0..items.len() {
            let it = &items[i];
            let before = pen;
            pen += places[i].advance;
            if it.flags & flag::HIDDEN != 0 { continue; }
            if it.class != class::MARK && !unicode::of(it.c).is_mark() {
                (on, room, pen) = (Some(i), None, if self.backward { 0.0 } else { places[i].advance });
                continue;
            }
            let Some(base) = on else { continue };
            if room.is_none() { room = self.face.bounds_by(items[base].glyph, budget); }
            let (Some(room), Some(own)) = (&mut room, self.face.bounds_by(it.glyph, budget)) else { continue };
            let between = if self.backward { pen } else { -before };
            let p = &mut places[i];
            p.x = between + (room[0] + room[2] - own[0] - own[2]) / 2.0;
            match unicode::of(it.c).class() {
                // Above, and on a side above.
                27 | 28 | 30 | 31 | 34 | 35 | 228..=230 | 232 | 234 => {
                    p.y = (room[3] + gap - own[1]).max(0.0);
                    room[3] = own[3] + p.y;
                }
                10..=20 | 22 | 29 | 32 | 218 | 220 | 222 | 233 => {
                    p.y = (room[1] - gap - own[3]).min(0.0);
                    room[1] = own[1] + p.y;
                }
                _ => {}
            }
        }
    }

    /// The width of a space that the font has no glyph for, when another stands for it.
    fn space(&self, it: &Item) -> Option<f32> {
        let em = self.face.units();
        let by = match it.c {
            0x2000 | 0x2002 => 2.0,
            0x2001 | 0x2003 => 1.0,
            0x2004 => 3.0,
            0x2005 => 4.0,
            0x2006 => 6.0,
            0x2009 => 5.0,
            0x200a => 10.0,
            0x202f => 5.0,
            0x205f => 4.5,
            _ => return None,
        };
        self.face.find(it.c).is_none().then_some(em / by)
    }

    // ---- characters to glyphs ------------------------------------------------------------------

    fn characters(&self, text: &str, range: Range<usize>) -> Vec<Item> {
        let mut items: Vec<Item> = Vec::with_capacity(range.len());
        let mut all = text[range.clone()].char_indices().map(|(i, c)| ((range.start + i) as u32, u32::from(c))).peekable();
        let splits = matches!(self.engine, Engine::Indic(_) | Engine::Universal);
        while let Some((cluster, c)) = all.next() {
            let c = if self.backward { unicode::mirrored(c).filter(|&m| self.face.find(m).is_some()).unwrap_or(c) } else { c };
            let mut add = |c: u32, glyph: u16, flags: u8| items.push(Item { glyph, cluster, c, mask: self.first, flags, ..Item::default() });
            // A letter and the selector of one of its variants are one.
            if let Some(&(_, s @ (0xfe00..=0xfe0f | 0xe0100..=0xe01ef))) = all.peek() {
                if let Some(found) = self.face.selected(c, s) {
                    if let Some(g) = found.or_else(|| self.face.find(c)) {
                        add(c, g, 0);
                        all.next();
                        continue;
                    }
                }
            }
            let r = unicode::of(c);
            if matches!(self.engine, Engine::Thai) && matches!(c, 0xe33 | 0xeb3) {
                let (ring, letter) = if c == 0xe33 { (0xe4d, 0xe32) } else { (0xecd, 0xeb2) };
                if let (Some(a), Some(b)) = (self.face.find(ring), self.face.find(letter)) {
                    add(ring, a, 0);
                    add(letter, b, 0);
                    // The ring goes under the marks of tone that are before it.
                    let at = items.len() - 2;
                    let mut to = at;
                    while to > 0 && matches!(items[to - 1].c, 0xe31 | 0xe34..=0xe37 | 0xe47..=0xe4e | 0xeb1 | 0xeb4..=0xeb7 | 0xebb | 0xec8..=0xece) { to -= 1; }
                    if to < at {
                        let low = items[to].cluster;
                        items[to..=at].rotate_right(1);
                        for it in &mut items[to..] { it.cluster = low; }
                    }
                    continue;
                }
            }
            if matches!(self.engine, Engine::Khmer) && clusters::khmer_split(c) {
                if let (Some(a), Some(b)) = (self.face.find(0x17c1), self.face.find(c)) {
                    add(0x17c1, a, 0);
                    add(c, b, 0);
                    continue;
                }
            }
            let hidden = if r.ignorable() { flag::HIDDEN | match c { 0x200c => flag::NON_JOINER, 0x200d => flag::JOINER, _ => 0 } } else { 0 };
            if splits && matches!(r.syllabic(), syllabic::VOWEL_DEPENDENT) || !splits && hidden == 0 && self.face.find(c).is_none() {
                let mut parts = Vec::new();
                if self.parts(c, &mut parts, 0) && parts.len() > 1 {
                    for (c, g) in parts { add(c, g, 0); }
                    continue;
                }
            }
            match self.face.find(c).or_else(|| self.face.find(other(c)?)) {
                Some(g) => add(c, g, hidden),
                None if hidden != 0 => add(c, 0, hidden),
                // A letter that a font has only with its mark as one character.
                None => {
                    let whole = unicode::decomposed(c).filter(|d| d.1 == 0).and_then(|d| Some((d.0, self.face.find(d.0)?)));
                    let (c, g) = whole.unwrap_or((c, 0));
                    add(c, g, 0);
                }
            }
        }
        self.sort_marks(&mut items);
        if !splits && !matches!(self.engine, Engine::Khmer | Engine::Myanmar) { self.compose(&mut items); }
        items
    }
    /// The parts of a character by its canonical decomposition, if the font has them all.
    fn parts(&self, c: u32, all: &mut Vec<(u32, u16)>, depth: u8) -> bool {
        if depth < 8 {
            if let Some((a, b)) = unicode::decomposed(c).filter(|d| d.1 != 0) {
                let n = all.len();
                if self.parts(a, all, depth + 1) && self.parts(b, all, depth + 1) { return true; }
                all.truncate(n);
            }
        }
        self.face.find(c).map(|g| all.push((c, g))).is_some()
    }
    /// Put marks on one letter in their canonical order, or in the one that fonts of a script expect.
    fn sort_marks(&self, items: &mut [Item]) {
        // Fonts with tables of Apple expect this order of Hebrew too.
        let engine = if self.script.name() == *b"Hebr" { Engine::Hebrew } else { self.engine };
        let class = |c: u32| -> u8 {
            let class = unicode::of(c).class();
            match engine {
                // The signs inside a letter and on it come before the vowels around it.
                Engine::Hebrew => match c { 0x5c1 | 0x5c2 => 8, 0x5bc => 9, 0x5bf => 10, _ => class },
                // Unicode's Technical Report 53: shadda first, and a hamza that is part of its letter before all others.
                Engine::Arabic => match c { 0x654 | 0x655 | 0x658 | 0x6dc | 0x6e3 | 0x6e7 | 0x6e8 | 0x8ca | 0x8cb | 0x8cd..=0x8cf | 0x8d3 | 0x8f3 => 1, 0x651 => 2, _ => class },
                _ => class,
            }
        };
        let mut i = 0;
        while i < items.len() {
            if items[i].c < 0x300 || class(items[i].c) == 0 { i += 1; continue; }
            let from = i;
            while i < items.len() && class(items[i].c) != 0 { i += 1; }
            if i - from > 1 {
                let low = items[from..i].iter().map(|it| it.cluster).min().unwrap_or(0);
                let was: Vec<u32> = items[from..i].iter().map(|it| it.c).collect();
                items[from..i].sort_by_key(|it| class(it.c));
                if items[from..i].iter().map(|it| it.c).ne(was) { for it in &mut items[from..i] { it.cluster = low; } }
            }
        }
    }
    fn compose(&self, items: &mut Vec<Item>) {
        // Hebrew has letters with their signs that text never holds, for fonts that cannot put a sign in its place.
        let pointed = |a: u32, b: u32| (self.engine == Engine::Hebrew && !self.marks).then(|| (0xfb1d..=0xfb4e).find(|&c| unicode::decomposed(c) == Some((a, b)))).flatten();
        // Nearly all text has nothing to put together.
        if !items.iter().any(|it| it.c >= 0x300 && (unicode::of(it.c).is_mark() || (0x1160..0x1200).contains(&it.c))) { return; }
        let mut out: Vec<Item> = Vec::with_capacity(items.len());
        let (mut letter, mut last) = (None::<usize>, 0);
        for &it in items.iter() {
            let class = unicode::of(it.c).class();
            if let Some(l) = letter {
                let next = l + 1 == out.len();
                if next || (last != 0 && last < class) {
                    if let Some((c, g)) = unicode::composed(out[l].c, it.c).or_else(|| pointed(out[l].c, it.c)).and_then(|c| Some((c, self.face.find(c)?))) {
                        (out[l].c, out[l].glyph) = (c, g);
                        continue;
                    }
                }
            }
            if class == 0 { letter = Some(out.len()); }
            last = class;
            out.push(it);
        }
        *items = out;
    }

    // ---- what each script needs ----------------------------------------------------------------

    /// Find the syllables, and which form of a letter is wanted.
    fn prepare(&self, items: &mut Vec<Item>) {
        match self.engine {
            Engine::Plain | Engine::Hebrew | Engine::Thai => {}
            Engine::Hangul => {
                for it in items.iter_mut() {
                    it.mask |= match it.c {
                        0x1100..=0x115f | 0xa960..=0xa97f => bit::LJMO,
                        0x1160..=0x11a7 | 0xd7b0..=0xd7ca => bit::VJMO,
                        0x11a8..=0x11ff | 0xd7cb..=0xd7ff => bit::TJMO,
                        _ => 0,
                    };
                }
            }
            Engine::Arabic => join(items),
            Engine::Indic(s) => {
                indic::classify(items, &s);
                self.split(items, |items, i| indic::syllable(items, i), indic::cat::PLACEHOLDER);
            }
            Engine::Khmer => {
                clusters::khmer_classify(items);
                self.split(items, clusters::khmer_cluster, clusters::khmer::PLACEHOLDER);
            }
            Engine::Myanmar => {
                clusters::myanmar_classify(items);
                self.split(items, clusters::myanmar_cluster, clusters::myanmar::GENERIC);
            }
            Engine::Universal => {
                clusters::classify(items);
                self.split(items, clusters::cluster, clusters::cat::GENERIC);
                if joins(&self.script.name()) { join(items); }
                each(items, |part, _| {
                    // A reph goes on a letter that is there.
                    let reph = part.len() > 2 && !(part.len() == 3 && matches!(part[2].category, clusters::cat::JOINER | clusters::cat::NON_JOINER));
                    for (i, it) in part.iter_mut().enumerate() { it.mask |= bit::PREF | if reph && i < 3 { bit::RPHF } else { 0 } }
                });
            }
        }
    }
    /// Number the syllables, and put a dotted circle before the marks of a broken one.
    fn split(&self, items: &mut Vec<Item>, find: impl Fn(&[Item], usize) -> (usize, bool), base: u8) {
        let circle = self.face.find(0x25cc);
        let mut out: Vec<Item> = Vec::new();
        let (mut i, mut n) = (0, 0u16);
        while i < items.len() {
            let (end, broken) = find(items, i);
            let end = end.clamp(i + 1, items.len());
            n = n.wrapping_add(1);
            for it in &mut items[i..end] { it.syllable = n; }
            if let (true, Some(glyph)) = (broken, circle) {
                // The items before this one are as they were.
                if out.is_empty() && i > 0 { out.extend_from_slice(&items[..i]); }
                out.push(Item { glyph, c: 0x25cc, class: class::BASE, category: base, flags: 0, order: 0, ligature: 0, part: 0, parts: 0, mark_class: 0, ..items[i] });
                out.extend_from_slice(&items[i..end]);
            } else if !out.is_empty() {
                out.extend_from_slice(&items[i..end]);
            }
            i = end;
        }
        if !out.is_empty() { *items = out; }
    }

    fn between(&self, items: &mut [Item], budget: &Budget, then: Then, word: bool) {
        let engine = self.engine;
        // No syllable takes more than the square of its length, and a font may have made one long.
        each(items, |part, before| if budget.spend(part.len() + part.len() * part.len() / 16).is_some() { match (engine, then) {
            (Engine::Indic(s), Then::Initial) => if indic_part(part) { indic::before(part, self, budget, &s) },
            (Engine::Indic(s), Then::Final) => if indic_part(part) { indic::after(part, self, &s, before.map_or(word, |b| !unicode::letter(b))) },
            (Engine::Khmer, _) => if part[0].category != clusters::khmer::OTHER { clusters::khmer_reorder(part) },
            (Engine::Myanmar, _) => if part[0].category != clusters::myanmar::OTHER { clusters::myanmar_reorder(part) },
            (_, Then::Reph) => clusters::note(part, self, bit::RPHF),
            (_, Then::Pref) => clusters::note(part, self, bit::PREF),
            (_, Then::Reorder) => clusters::reorder(part),
            _ => {}
        } });
    }
}
fn indic_part(part: &[Item]) -> bool {
    !matches!(part[0].category, indic::cat::OTHER | indic::cat::JOINER | indic::cat::NON_JOINER)
}

/// Do something with each syllable, with the character before it.
fn each(items: &mut [Item], mut f: impl FnMut(&mut [Item], Option<u32>)) {
    let (mut from, mut before) = (0, None);
    while from < items.len() {
        let syllable = items[from].syllable;
        let to = items[from..].iter().position(|it| it.syllable != syllable).map_or(items.len(), |n| from + n);
        let last = items[to - 1].c;
        f(&mut items[from..to], before);
        before = Some(last);
        from = to;
    }
}

/// What a glyph is where the font does not say: a mark, or a letter.
fn guess(c: u32) -> u8 {
    if matches!(unicode::of(c).category(), gc::MN | gc::ME) && !unicode::of(c).ignorable() { class::MARK } else { class::BASE }
}
/// A character that looks the same.
fn other(c: u32) -> Option<u32> {
    Some(match c {
        0xa0 | 0x2000..=0x200a | 0x202f | 0x205f => 0x20,
        0x2010 | 0x2011 => if c == 0x2011 { 0x2010 } else { 0x2d },
        0x2bc => 0x2019,
        _ => return None,
    })
}

/// The joining of Arabic and the scripts that are written like it.
fn join(items: &mut [Item]) {
    let forms = bit::ISOL | bit::FINA | bit::MEDI | bit::INIT;
    let mut last: Option<usize> = None;
    let mut before = joining::NONE;
    let mut joined = false;
    for i in 0..items.len() {
        let (c, kind) = (items[i].c, unicode::of(items[i].c).joining());
        if kind == joining::TRANSPARENT { continue; }
        let to_right = matches!(kind, joining::DUAL | joining::RIGHT | joining::CAUSING);
        let to_left = matches!(before, joining::DUAL | joining::LEFT | joining::CAUSING);
        let now = to_right && to_left;
        if let Some(l) = last {
            if now {
                let it = &mut items[l];
                it.mask = it.mask & !forms | if joined { bit::MEDI } else { bit::INIT };
            }
        }
        let it = &mut items[i];
        it.mask &= !forms;
        if kind != joining::NONE {
            it.mask |= if now { bit::FINA } else { bit::ISOL };
            // The Alaph of Syriac has forms of its own.
            if c == 0x710 && last.is_some() && before != joining::NONE { it.mask |= bit::FIN2; }
        }
        (last, before, joined) = (Some(i), kind, now);
    }
    // In the middle of a word it is for an Alaph that is joined, and at the end for one that is not.
    for i in 0..items.len() {
        if items[i].mask & bit::FIN2 == 0 { continue; }
        let letter = |j: &usize| unicode::of(items[*j].c).joining() != joining::TRANSPARENT;
        let (left, right) = ((0..i).rev().find(letter), (i + 1..items.len()).find(letter));
        let middle = right.is_some_and(|r| unicode::of(items[r].c).joining() != joining::NONE);
        let stroke = left.is_some_and(|l| matches!(items[l].c, 0x715 | 0x716 | 0x72a | 0x72f));
        let it = &mut items[i];
        let joined = it.mask & bit::FINA != 0;
        it.mask &= !bit::FIN2;
        match (middle, joined) {
            (true, true) => it.mask = it.mask & !forms | bit::MED2,
            (false, false) => it.mask = it.mask & !forms | if stroke { bit::FIN3 } else { bit::FIN2 },
            _ => {}
        }
    }
}

/// Letters that join their neighbors, beside Arabic and Syriac.
fn joins(name: &Tag) -> bool {
    matches!(name, b"Mong" | b"Nkoo" | b"Mand" | b"Mani" | b"Phag" | b"Phlp" | b"Adlm" | b"Rohg" | b"Sogd" | b"Sogo" | b"Chrs" | b"Ougr" | b"Arab" | b"Syrc" | b"Gara")
}
fn universal(name: &Tag) -> bool {
    joins(name) || matches!(name,
        b"Sinh" | b"Tibt" | b"Ahom" | b"Bali" | b"Batk" | b"Berf" | b"Bhks" | b"Brah" | b"Bugi" | b"Buhd" | b"Cakm" | b"Cham" | b"Diak" | b"Dogr" | b"Dupl" | b"Gong" | b"Gonm" | b"Gran" | b"Gukh" | b"Hano"
        | b"Java" | b"Kali" | b"Kawi" | b"Khar" | b"Khoj" | b"Kits" | b"Krai" | b"Kthi" | b"Lana" | b"Lepc" | b"Limb" | b"Mahj" | b"Maka" | b"Marc" | b"Medf" | b"Modi" | b"Mtei" | b"Mult" | b"Nagm" | b"Nand"
        | b"Newa" | b"Hmnp" | b"Hmng" | b"Onao" | b"Plrd" | b"Rjng" | b"Saur" | b"Shrd" | b"Sidd" | b"Sind" | b"Soyo" | b"Sund" | b"Sunu" | b"Sylo" | b"Tagb" | b"Takr" | b"Tale" | b"Tavt" | b"Tayo" | b"Tfng"
        | b"Tglg" | b"Tirh" | b"Tnsa" | b"Todr" | b"Tols" | b"Toto" | b"Tutg" | b"Vith" | b"Wcho" | b"Yezi" | b"Zanb" | b"Cpmn" | b"Elym")
}
impl Script {
    /// Its letters change with what is beside them, or are not in the order in which they are drawn, so that its text has to be
    /// shaped by a `Plan`: one glyph for each letter, from left to right, does not show it.
    pub fn is_complex(self) -> bool {
        let name = self.name();
        self.is_right_to_left() || universal(&name) || indic::script(&name).is_some() || matches!(&name, b"Thai" | b"Laoo" | b"Khmr" | b"Mymr")
    }
}
/// OpenType's names of a script, the newest first, and then what a font may have for all scripts.
fn tags(name: &Tag) -> Vec<Tag> {
    let mut all: Vec<Tag> = Vec::new();
    let newer: Option<&Tag> = match name {
        b"Deva" => Some(b"dev2"),
        b"Beng" => Some(b"bng2"),
        b"Guru" => Some(b"gur2"),
        b"Gujr" => Some(b"gjr2"),
        b"Orya" => Some(b"ory2"),
        b"Taml" => Some(b"tml2"),
        b"Telu" => Some(b"tel2"),
        b"Knda" => Some(b"knd2"),
        b"Mlym" => Some(b"mlm2"),
        b"Mymr" => Some(b"mym2"),
        _ => None,
    };
    all.extend(newer);
    all.push(match name {
        b"Laoo" => *b"lao ",
        b"Yiii" => *b"yi  ",
        b"Nkoo" => *b"nko ",
        b"Vaii" => *b"vai ",
        b"Hira" | b"Kana" => *b"kana",
        b"Zyyy" | b"Zinh" | b"Zzzz" => *b"DFLT",
        n => [n[0].to_ascii_lowercase(), n[1], n[2], n[3]],
    });
    all.extend([*b"DFLT", *b"dflt", *b"latn"]);
    all
}

/// OpenType's tag of a language, from a tag of BCP 47 as `ur` or `zh-Hant-HK`, for `Plan::new`.
pub fn language(name: &str) -> Option<Tag> {
    const TAGS: [(&[u8], &Tag); 108] = [
    (b"af", b"AFK "), (b"am", b"AMH "), (b"ar", b"ARA "), (b"as", b"ASM "), (b"az", b"AZE "), (b"ba", b"BSH "), (b"be", b"BEL "), (b"bg", b"BGR "),
    (b"bn", b"BEN "), (b"bo", b"TIB "), (b"br", b"BRE "), (b"bs", b"BOS "), (b"ca", b"CAT "), (b"ce", b"CHE "), (b"ckb", b"KUR "), (b"cs", b"CSY "),
    (b"cy", b"WEL "), (b"da", b"DAN "), (b"de", b"DEU "), (b"dv", b"DIV "), (b"dz", b"DZN "), (b"el", b"ELL "), (b"en", b"ENG "), (b"eo", b"NTO "),
    (b"es", b"ESP "), (b"et", b"ETI "), (b"eu", b"EUQ "), (b"fa", b"FAR "), (b"fi", b"FIN "), (b"fo", b"FOS "), (b"fr", b"FRA "), (b"ga", b"IRI "),
    (b"gd", b"GAE "), (b"gl", b"GAL "), (b"gu", b"GUJ "), (b"he", b"IWR "), (b"hi", b"HIN "), (b"hr", b"HRV "), (b"hu", b"HUN "), (b"hy", b"HYE "),
    (b"id", b"IND "), (b"is", b"ISL "), (b"it", b"ITA "), (b"ja", b"JAN "), (b"ka", b"KAT "), (b"kk", b"KAZ "), (b"km", b"KHM "), (b"kn", b"KAN "),
    (b"ko", b"KOR "), (b"ks", b"KSH "), (b"ku", b"KUR "), (b"ky", b"KIR "), (b"la", b"LAT "), (b"lb", b"LTZ "), (b"lo", b"LAO "), (b"lt", b"LTH "),
    (b"lv", b"LVI "), (b"mk", b"MKD "), (b"ml", b"MAL "), (b"mn", b"MNG "), (b"mni", b"MNI "), (b"mr", b"MAR "), (b"ms", b"MLY "), (b"mt", b"MTS "),
    (b"my", b"BRM "), (b"nb", b"NOR "), (b"ne", b"NEP "), (b"nl", b"NLD "), (b"nn", b"NYN "), (b"no", b"NOR "), (b"nqo", b"NKO "), (b"or", b"ORI "),
    (b"pa", b"PAN "), (b"pl", b"PLK "), (b"ps", b"PAS "), (b"pt", b"PTG "), (b"ro", b"ROM "), (b"ru", b"RUS "), (b"sa", b"SAN "), (b"sat", b"SAT "),
    (b"sd", b"SND "), (b"se", b"NSM "), (b"si", b"SNH "), (b"sk", b"SKY "), (b"sl", b"SLV "), (b"so", b"SML "), (b"sq", b"SQI "), (b"sr", b"SRB "),
    (b"sv", b"SVE "), (b"sw", b"SWK "), (b"syr", b"SYR "), (b"ta", b"TAM "), (b"te", b"TEL "), (b"tg", b"TAJ "), (b"th", b"THA "), (b"ti", b"TGY "),
    (b"tk", b"TKM "), (b"tr", b"TRK "), (b"tt", b"TAT "), (b"ug", b"UYG "), (b"uk", b"UKR "), (b"ur", b"URD "), (b"uz", b"UZB "), (b"vi", b"VIT "),
    (b"yi", b"JII "), (b"yo", b"YBA "), (b"zh", b"ZHS "), (b"zu", b"ZUL "),
    ];
    let mut parts = name.split(['-', '_']);
    let first = parts.next()?.to_ascii_lowercase();
    if first == "zh" {
        let (mut tag, mut of) = (*b"ZHS ", None);
        for part in parts.map(str::to_ascii_lowercase) {
            match part.as_str() {
                "hant" => of = of.or(Some(*b"ZHT ")),
                "hans" => of = Some(*b"ZHS "),
                "tw" | "mo" => tag = *b"ZHT ",
                "hk" if of != Some(*b"ZHS ") => return Some(*b"ZHH "),
                _ => {}
            }
        }
        return Some(of.unwrap_or(tag));
    }
    TAGS.iter().find(|t| t.0 == first.as_bytes()).map(|t| *t.1)
}
