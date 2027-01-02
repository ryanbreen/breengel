//! Scripts that are written in clusters and have no specification of India's kind: Khmer, Myanmar, and all that the
//! Universal Shaping Engine has (Sinhala, Tibetan, Javanese, Balinese, and many more), by Microsoft's pages on each.
//!
//! Every function here finds one cluster, says whether it is broken, or puts its parts in the order of the fonts.

use alloc::vec::Vec;

use crate::layout::{flag, Item};
use crate::shape::{bit, Plan};
use crate::unicode::{self, gc, positional as p, syllabic as s};

// ---- the Universal Shaping Engine ----------------------------------------------------------------

/// The classes of the specification. Those from `MEDIAL_PRE` to `FINAL_MODIFIER` are in the order that they have in a cluster.
pub(crate) mod cat {
    pub const OTHER: u8 = 0;
    pub const BASE: u8 = 1;
    pub const GENERIC: u8 = 2;
    pub const NUMBER: u8 = 3;
    pub const SINGLE: u8 = 4;
    pub const SYMBOL: u8 = 5;
    pub const REPHA: u8 = 6;
    pub const STACKER: u8 = 7;
    pub const SELECTOR: u8 = 8;
    pub const HALANT: u8 = 9;
    pub const NUMBER_JOINER: u8 = 10;
    pub const SUBJOINED: u8 = 11;
    pub const KILLER: u8 = 12;
    pub const NON_JOINER: u8 = 13;
    pub const JOINER: u8 = 14;
    pub const GRAPHEME_JOINER: u8 = 15;
    pub const ABOVE: u8 = 16;
    pub const BELOW: u8 = 17;
    pub const MEDIAL_PRE: u8 = 20;
    pub const MEDIAL_ABOVE: u8 = 21;
    pub const MEDIAL_BELOW: u8 = 22;
    pub const MEDIAL_POST: u8 = 23;
    pub const VOWEL_PRE: u8 = 24;
    pub const VOWEL_ABOVE: u8 = 25;
    pub const VOWEL_BELOW: u8 = 26;
    pub const VOWEL_POST: u8 = 27;
    pub const MARK_PRE: u8 = 28;
    pub const MARK_ABOVE: u8 = 29;
    pub const MARK_BELOW: u8 = 30;
    pub const MARK_POST: u8 = 31;
    pub const FINAL_ABOVE: u8 = 32;
    pub const FINAL_BELOW: u8 = 33;
    pub const FINAL_POST: u8 = 34;
    pub const FINAL_MODIFIER: u8 = 35;
    /// A mark that Unicode gives no place in a cluster. It may be anywhere in one.
    pub const FREE: u8 = 36;
}
use cat::*;

pub(crate) fn classify(items: &mut [Item]) {
    for it in items {
        let r = unicode::of(it.c);
        let (letter, place) = (r.category() == gc::LO, r.positional());
        // The first of four classes for a place: on the left, above, below, and on the right.
        let side = |first: u8| first + match place {
            p::LEFT | p::LEFT_RIGHT | p::TOP_LEFT | p::TOP_LEFT_RIGHT | p::BOTTOM_LEFT | p::TOP_BOTTOM_LEFT | p::VISUAL_LEFT => 0,
            p::TOP | p::TOP_BOTTOM | p::TOP_BOTTOM_RIGHT | p::TOP_RIGHT => 1,
            p::BOTTOM | p::OVERSTRUCK | p::BOTTOM_RIGHT => 2,
            _ => 3,
        };
        it.category = match (it.c, r.syllabic()) {
            (0x34f, _) => GRAPHEME_JOINER,
            (0x25cc | 0x2015 | 0x2022 | 0x25fb..=0x25fe, _) => GENERIC,
            _ if r.selector() => SELECTOR,
            (_, s::CONSONANT_PLACEHOLDER) => GENERIC,
            (_, s::NUMBER | s::CONSONANT | s::CONSONANT_HEAD_LETTER | s::TONE_LETTER | s::VOWEL_INDEPENDENT) => BASE,
            (_, s::AVAGRAHA | s::BINDU | s::CONSONANT_FINAL | s::CONSONANT_MEDIAL | s::CONSONANT_SUBJOINED | s::VOWEL | s::VOWEL_DEPENDENT | s::CONSONANT_INITIAL_POSTFIXED) if letter => BASE,
            (_, s::NUKTA | s::GEMINATION_MARK | s::CONSONANT_KILLER) => if place == p::BOTTOM { BELOW } else { ABOVE },
            (_, s::CONSONANT_WITH_STACKER) => STACKER,
            (_, s::CONSONANT_FINAL | s::CONSONANT_SUCCEEDING_REPHA) => if place == p::TOP { FINAL_ABOVE } else if place == p::BOTTOM { FINAL_BELOW } else { FINAL_POST },
            (_, s::SYLLABLE_MODIFIER) => FINAL_MODIFIER,
            (_, s::VIRAMA | s::INVISIBLE_STACKER) => HALANT,
            (_, s::NUMBER_JOINER) => NUMBER_JOINER,
            (_, s::CONSONANT_DEAD | s::MODIFYING_LETTER) => SINGLE,
            (_, s::CONSONANT_MEDIAL | s::CONSONANT_INITIAL_POSTFIXED) => side(MEDIAL_PRE),
            (_, s::BRAHMI_JOINING_NUMBER) => NUMBER,
            (_, s::CONSONANT_PRECEDING_REPHA | s::CONSONANT_PREFIXED) => REPHA,
            (_, s::REORDERING_KILLER) => KILLER,
            (_, s::CONSONANT_SUBJOINED) => SUBJOINED,
            (_, s::VOWEL | s::VOWEL_DEPENDENT | s::PURE_KILLER) => side(VOWEL_PRE),
            (_, s::BINDU | s::TONE_MARK | s::CANTILLATION_MARK | s::REGISTER_SHIFTER | s::VISARGA) => side(MARK_PRE),
            (_, s::NON_JOINER) => NON_JOINER,
            (_, s::JOINER) => JOINER,
            _ if matches!(r.joining(), 2..=4) => BASE,
            _ if matches!(r.category(), gc::SO | gc::SC) => SYMBOL,
            _ if r.is_mark() => FREE,
            _ => OTHER,
        };
    }
}

pub(crate) fn cluster(items: &[Item], from: usize) -> (usize, bool) {
    let at = |i: usize| items.get(i).map_or(OTHER, |it| it.category);
    // Passes over what has no effect on a cluster. A non-joiner ends one, unless a mark follows.
    let past = |mut i: usize| {
        while matches!(at(i), GRAPHEME_JOINER | FREE) || at(i) == JOINER || at(i) == NON_JOINER && (matches!(at(i + 1), HALANT | SUBJOINED | KILLER | ABOVE..=FINAL_MODIFIER)) { i += 1; }
        i
    };
    let on = |mut i: usize, c: u8| {
        while at(past(i)) == c { i = past(i) + 1; }
        i
    };
    let marked = |i: usize| on(on(i, ABOVE), BELOW);
    let end = |i: usize| {
        let mut i = past(i);
        if at(i) == NON_JOINER { i += 1; }
        i
    };
    let mut i = from;
    if matches!(at(i), REPHA | STACKER) && matches!(at(past(i + 1)), BASE | GENERIC) { i = past(i + 1); }
    let mut broken = false;
    match at(i) {
        OTHER | SINGLE | SELECTOR | NON_JOINER | JOINER | GRAPHEME_JOINER => {
            i += 1;
            if at(i) == SELECTOR { i += 1; }
            return (end(i), false);
        }
        NUMBER => {
            i += 1;
            if at(i) == SELECTOR { i += 1; }
            while at(past(i)) == NUMBER_JOINER {
                i = past(i) + 1;
                if at(past(i)) == NUMBER { i = past(i) + 1; } else { break; }
            }
            return (end(i), false);
        }
        SYMBOL => {
            i += 1;
            if at(i) == SELECTOR { i += 1; }
            return (end(marked(i)), false);
        }
        BASE | GENERIC => {
            i += 1;
            if at(i) == SELECTOR { i += 1; }
        }
        REPHA | STACKER => return (i + 1, true),
        _ => broken = true,
    }
    i = marked(i);
    loop {
        let j = past(i);
        if at(j) == SUBJOINED {
            i = marked(j + 1);
        } else if at(j) == HALANT && at(past(j + 1)) == BASE && !broken {
            i = past(j + 1) + 1;
            if at(i) == SELECTOR { i += 1; }
            i = marked(i);
        } else {
            break;
        }
    }
    if matches!(at(past(i)), HALANT | KILLER) {
        return (end(past(i) + 1), broken);
    }
    for class in MEDIAL_PRE..=FINAL_MODIFIER {
        if class == MARK_PRE {
            // The parts of one vowel are in any order.
            while i > from && matches!(at(i), VOWEL_PRE..=VOWEL_POST) && items[i].cluster == items[i - 1].cluster { i += 1; }
            // The halant of Sinhala makes a vowel long.
            if items.get(i).is_some_and(|it| it.c == 0xdca) { i += 1; }
        }
        let once = class <= MEDIAL_POST || class == FINAL_MODIFIER;
        if once { if at(past(i)) == class { i = past(i) + 1; } } else { i = on(i, class); }
    }
    (end(i.max(from + 1)), broken)
}

/// The reordering of a cluster when its basic forms are made.
pub(crate) fn reorder(items: &mut [Item]) {
    let halant = |it: &Item| it.category == HALANT && it.flags & flag::LIGATED == 0;
    let n = items.len();
    let cluster = items.iter().map(|it| it.cluster).min().unwrap_or(0);
    if items[0].category == REPHA && n > 1 {
        let mut i = 1;
        while i < n && !halant(&items[i]) && !(MEDIAL_PRE..=FINAL_MODIFIER).contains(&items[i].category) { i += 1; }
        items[..i].rotate_left(1);
        for it in items.iter_mut() { it.cluster = cluster; }
    }
    let (mut to, mut moved) = (0, 0);
    for i in 0..n {
        if halant(&items[i]) {
            to = i + 1;
            if to < n && matches!(items[to].category, JOINER | NON_JOINER) { to += 1; }
        } else if matches!(items[i].category, VOWEL_PRE | MARK_PRE) && to < i {
            // Of a sign that the font made several of, only the first goes to the left.
            if items[i].flags & flag::MULTIPLIED != 0 && items[i].ligature == moved { continue; }
            moved = if items[i].flags & flag::MULTIPLIED != 0 { items[i].ligature } else { 0 };
            items[to..=i].rotate_right(1);
            for it in items[to..=i].iter_mut() { it.cluster = cluster; }
        }
    }
}

// ---- Khmer -----------------------------------------------------------------------------------------

pub(crate) mod khmer {
    pub const OTHER: u8 = 0;
    pub const BASE: u8 = 1;
    pub const RO: u8 = 2;
    pub const COENG: u8 = 3;
    pub const VOWEL_PRE: u8 = 4;
    pub const VOWEL: u8 = 5;
    pub const SHIFTER: u8 = 6;
    pub const SIGN: u8 = 7;
    pub const NON_JOINER: u8 = 8;
    pub const JOINER: u8 = 9;
    pub const PLACEHOLDER: u8 = 10;
}

pub(crate) fn khmer_classify(items: &mut [Item]) {
    for it in items {
        it.category = match it.c {
            0x179a => khmer::RO,
            0x1780..=0x17b3 => khmer::BASE,
            0x17d2 => khmer::COENG,
            0x17c1..=0x17c3 => khmer::VOWEL_PRE,
            0x17b4..=0x17c5 => khmer::VOWEL,
            0x17c9 | 0x17ca => khmer::SHIFTER,
            0x17c6..=0x17d1 | 0x17d3 | 0x17dd => khmer::SIGN,
            0x200c => khmer::NON_JOINER,
            0x200d => khmer::JOINER,
            0xa0 | 0x25cc | 0x17e0..=0x17e9 | 0x2d | 0xd7 | 0x2010..=0x2014 => khmer::PLACEHOLDER,
            _ => khmer::OTHER,
        };
    }
}
pub(crate) fn khmer_cluster(items: &[Item], from: usize) -> (usize, bool) {
    use khmer::*;
    let at = |i: usize| items.get(i).map_or(OTHER, |it| it.category);
    let mut i = from;
    let broken = !matches!(at(i), BASE | RO | PLACEHOLDER);
    if broken && !matches!(at(i), COENG | VOWEL_PRE | VOWEL | SHIFTER | SIGN) {
        return (i + 1, false);
    }
    if !broken { i += 1; }
    loop {
        match at(i) {
            COENG if matches!(at(i + 1), BASE | RO) => i += 2,
            COENG => { i += 1; break; }
            VOWEL_PRE | VOWEL | SHIFTER | SIGN => i += 1,
            NON_JOINER | JOINER if matches!(at(i + 1), COENG | VOWEL_PRE | VOWEL | SHIFTER | SIGN) => i += 1,
            _ => break,
        }
    }
    (i.max(from + 1), broken)
}
/// The first part of a vowel that stands on both sides.
pub(crate) fn khmer_split(c: u32) -> bool {
    matches!(c, 0x17be..=0x17c0 | 0x17c4 | 0x17c5)
}
pub(crate) fn khmer_reorder(items: &mut [Item]) {
    use khmer::*;
    let cluster = items.iter().map(|it| it.cluster).min().unwrap_or(0);
    let n = items.len();
    for it in &mut items[1.min(n)..] { it.mask |= bit::BLWF | bit::ABVF | bit::PSTF; }
    let mut i = 1;
    let mut ro = false;
    while i < n {
        if items[i].category == COENG && !ro && i + 1 < n && items[i + 1].category == RO {
            // What comes after it is told of it by a feature of its own.
            for it in &mut items[i + 2..] { it.mask |= bit::CFAR; }
            for it in &mut items[i..i + 2] { it.mask = it.mask & !(bit::BLWF | bit::ABVF | bit::PSTF) | bit::PREF; }
            items[..i + 2].rotate_right(2);
            ro = true;
            i += 2;
        } else if items[i].category == VOWEL_PRE {
            items[..=i].rotate_right(1);
            i += 1;
        } else {
            i += 1;
        }
    }
    for it in items.iter_mut() { it.cluster = cluster; }
}

// ---- Myanmar ---------------------------------------------------------------------------------------

pub(crate) mod myanmar {
    pub const OTHER: u8 = 0;
    pub const CONSONANT: u8 = 1;
    /// A consonant that a kinzi may be made of.
    pub const KINZI: u8 = 2;
    pub const DIGIT: u8 = 3;
    pub const GENERIC: u8 = 4;
    pub const ANUSVARA: u8 = 5;
    pub const ASAT: u8 = 6;
    pub const DOT: u8 = 7;
    pub const HALANT: u8 = 8;
    pub const JOINER: u8 = 9;
    pub const MEDIAL_HA: u8 = 10;
    pub const MEDIAL_RA: u8 = 11;
    pub const MEDIAL_WA: u8 = 12;
    pub const MEDIAL_YA: u8 = 13;
    pub const TONE: u8 = 14;
    pub const VISARGA: u8 = 15;
    pub const ABOVE: u8 = 16;
    pub const BELOW: u8 = 17;
    pub const PRE: u8 = 18;
    pub const POST: u8 = 19;
    pub const SELECTOR: u8 = 20;
}
pub(crate) fn myanmar_classify(items: &mut [Item]) {
    use myanmar::*;
    for it in items {
        it.category = match it.c {
            0x1032 | 0x1036 => ANUSVARA,
            0x103a => ASAT,
            0x1004 | 0x101b | 0x105a => KINZI,
            0x1000..=0x102a | 0x103f | 0x104e | 0x1050..=0x1055 | 0x105b..=0x105d | 0x1061 | 0x1065 | 0x1066 | 0x106e..=0x1070 | 0x1075..=0x1081 | 0x108e
            | 0xaa60..=0xaa6f | 0xaa71..=0xaa76 | 0xaa7a | 0xa9e0..=0xa9e4 | 0xa9e7..=0xa9ef | 0xa9fa..=0xa9fe | 0xaa7e | 0xaa7f => CONSONANT,
            0x1041..=0x1049 | 0x1090..=0x1099 | 0xa9f0..=0xa9f9 => DIGIT,
            0x1037 => DOT,
            0xa0 | 0xd7 | 0x2012..=0x2015 | 0x2022 | 0x25cc | 0x25fb..=0x25fe | 0x1040 => GENERIC,
            0x1039 => HALANT,
            0x200c | 0x200d => JOINER,
            0x103e | 0x1060 => MEDIAL_HA,
            0x103c => MEDIAL_RA,
            0x103d | 0x1082 => MEDIAL_WA,
            0x103b | 0x105e | 0x105f => MEDIAL_YA,
            0x1063 | 0x1064 | 0x1069..=0x106d | 0xaa7b => TONE,
            0x1038 | 0x1087..=0x108d | 0x108f | 0x109a..=0x109c | 0xaa7c | 0xaa7d => VISARGA,
            0x102d | 0x102e | 0x1033..=0x1035 | 0x1071..=0x1074 | 0x1085 | 0x1086 | 0x109d | 0xa9e5 => ABOVE,
            0x102f | 0x1030 | 0x1058 | 0x1059 => BELOW,
            0x1031 | 0x1084 => PRE,
            0x102b | 0x102c | 0x1056 | 0x1057 | 0x1062 | 0x1067 | 0x1068 | 0x1083 => POST,
            0xfe00..=0xfe0f => SELECTOR,
            _ => OTHER,
        };
    }
}
fn kinzi(items: &[Item]) -> bool {
    use myanmar::*;
    matches!(items, [a, b, c, ..] if (a.category, b.category, c.category) == (KINZI, ASAT, HALANT))
}
pub(crate) fn myanmar_cluster(items: &[Item], from: usize) -> (usize, bool) {
    use myanmar::*;
    let at = |i: usize| items.get(i).map_or(OTHER, |it| it.category);
    let any = |mut i: usize, what: &[u8]| {
        while what.contains(&at(i)) { i += 1; }
        i
    };
    let one = |i: usize, what: u8| if at(i) == what { i + 1 } else { i };
    let mut i = from;
    if kinzi(&items[i..]) && matches!(at(i + 3), CONSONANT | KINZI | DIGIT | GENERIC) { i += 3; }
    let broken = !matches!(at(i), CONSONANT | KINZI | DIGIT | GENERIC);
    if broken && matches!(at(i), OTHER | JOINER | SELECTOR) {
        return (i + 1, false);
    }
    if !broken { i = one(i + 1, SELECTOR); }
    while at(i) == HALANT {
        i += 1;
        if !matches!(at(i), CONSONANT | KINZI) { return (one(i, JOINER).max(from + 1), broken); }
        i = one(i + 1, SELECTOR);
    }
    i = any(i, &[ASAT]);
    i = one(i, MEDIAL_YA);
    i = one(i, ASAT);
    i = one(i, MEDIAL_RA);
    i = one(i, MEDIAL_WA);
    i = one(i, ASAT);
    i = one(i, MEDIAL_HA);
    i = one(i, ASAT);
    i = any(i, &[PRE]);
    i = any(i, &[ABOVE]);
    i = any(i, &[BELOW]);
    i = any(i, &[ANUSVARA]);
    if at(i) == DOT { i = one(i + 1, ASAT); }
    while at(i) == POST {
        i = one(i + 1, MEDIAL_HA);
        i = any(i, &[ASAT]);
        i = any(i, &[ABOVE]);
        i = any(i, &[ANUSVARA]);
        if at(i) == DOT { i = one(i + 1, ASAT); }
    }
    while at(i) == TONE { i = any(i + 1, &[ANUSVARA, DOT, ASAT]); }
    i = any(i, &[VISARGA]);
    (one(i, JOINER).max(from + 1), broken)
}
pub(crate) fn myanmar_reorder(items: &mut [Item]) {
    use myanmar::*;
    let n = items.len();
    let first = if kinzi(items) && n > 3 { 3 } else { 0 };
    for it in &mut items[..first] { it.order = 3; }
    items[first].order = 2;
    // Where the run of vowels below is that an anusvara goes before: 4 comes before it, and 6 after.
    let mut now = 4;
    for it in &mut items[first + 1..] {
        it.order = match it.category {
            PRE => 0,
            MEDIAL_RA => 1,
            BELOW if now <= 5 => { now = 5; 5 }
            ANUSVARA if now == 5 => 4,
            _ => { if now == 5 { now = 6; } now }
        };
    }
    let cluster = items.iter().map(|it| it.cluster).min().unwrap_or(0);
    let mut sorted: Vec<Item> = items.to_vec();
    sorted.sort_by_key(|it| it.order);
    items.copy_from_slice(&sorted);
    for it in items.iter_mut() { it.cluster = cluster; }
}

/// What a stage made, in the scripts of the Universal Shaping Engine: a reph, or a part that goes before the base.
pub(crate) fn note(items: &mut [Item], plan: &Plan, which: u32) {
    if !plan.has(which) { return; }
    let n = if which == bit::RPHF { items.len().min(3) } else { items.len() };
    if let Some(it) = items[..n].iter_mut().find(|it| it.mask & which != 0 && it.flags & flag::SUBSTITUTED != 0) {
        it.category = if which == bit::RPHF { REPHA } else { VOWEL_PRE };
    }
}
