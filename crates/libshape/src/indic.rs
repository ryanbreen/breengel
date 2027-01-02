//! The nine scripts of India that have a shaping specification of their own: Devanagari, Bengali, Gurmukhi, Gujarati, Odia,
//! Tamil, Telugu, Kannada, and Malayalam (Microsoft's "Developing OpenType Fonts" for each, and the chapters of the
//! Unicode Standard on them).
//!
//! A syllable is found in the characters and put in the order that the fonts expect. The basic forms are made, and then
//! the parts whose place depends on them go to it: vowel signs on the left, the reph, and a Ra that goes before its base.

use alloc::vec::Vec;

use crate::data::{span, Budget};
use crate::layout::{flag, Item};
use crate::shape::{bit, Plan};
use crate::unicode::{self, gc, positional as p, syllabic as s};

/// What a character is in a syllable.
pub(crate) mod cat {
    pub const OTHER: u8 = 0;
    pub const CONSONANT: u8 = 1;
    pub const RA: u8 = 2;
    pub const VOWEL: u8 = 3;
    pub const NUKTA: u8 = 4;
    pub const HALANT: u8 = 5;
    pub const NON_JOINER: u8 = 6;
    pub const JOINER: u8 = 7;
    pub const MATRA: u8 = 8;
    pub const MODIFIER: u8 = 9;
    pub const VEDIC: u8 = 10;
    /// A space or a sign that marks may stand on.
    pub const PLACEHOLDER: u8 = 11;
    /// A letter that is a reph by itself.
    pub const REPHA: u8 = 12;
    pub const MEDIAL: u8 = 13;
    pub const SYMBOL: u8 = 14;
}
use cat::*;

/// Where a part goes in its syllable. They are sorted by these.
mod order {
    pub const REPH: u8 = 1;
    pub const BEFORE_HALF: u8 = 2;
    pub const HALF: u8 = 3;
    pub const BASE: u8 = 4;
    pub const AFTER_MAIN: u8 = 5;
    pub const BEFORE_BELOW: u8 = 7;
    pub const BELOW: u8 = 8;
    pub const AFTER_BELOW: u8 = 9;
    pub const BEFORE_POST: u8 = 10;
    pub const POST: u8 = 11;
    pub const AFTER_POST: u8 = 12;
    pub const MODIFIER: u8 = 14;
}

/// What is different from one script to another.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Script {
    first: u32,
    ra: u32,
    reph: u8,
    /// Its vowel signs on the left are beside the base, and not before the half forms.
    beside: bool,
    /// Consonants before the base have below-base forms too.
    below_before: bool,
}
pub(crate) fn script(name: &[u8; 4]) -> Option<Script> {
    use order::*;
    let (first, ra, reph, beside, below_before) = match name {
        b"Deva" => (0x900, 0x930, BEFORE_POST, false, true),
        b"Beng" => (0x980, 0x9b0, AFTER_BELOW, false, true),
        b"Guru" => (0xa00, 0xa30, BEFORE_BELOW, false, true),
        b"Gujr" => (0xa80, 0xab0, AFTER_POST, false, true),
        b"Orya" => (0xb00, 0xb30, AFTER_MAIN, false, true),
        b"Taml" => (0xb80, 0xbb0, AFTER_POST, true, true),
        b"Telu" => (0xc00, 0xc30, AFTER_POST, false, false),
        b"Knda" => (0xc80, 0xcb0, AFTER_POST, false, false),
        b"Mlym" => (0xd00, 0xd30, AFTER_MAIN, true, true),
        _ => return None,
    };
    Some(Script { first, ra, reph, beside, below_before })
}

/// Say what each character is, and where a vowel sign goes.
pub(crate) fn classify(items: &mut [Item], script: &Script) {
    for it in items {
        let r = unicode::of(it.c);
        it.order = 0;
        it.category = match r.syllabic() {
            s::CONSONANT | s::CONSONANT_DEAD | s::CONSONANT_WITH_STACKER | s::CONSONANT_PREFIXED if it.c == script.ra || it.c == 0x9f0 && script.first == 0x980 => RA,
            s::CONSONANT | s::CONSONANT_DEAD | s::CONSONANT_WITH_STACKER | s::CONSONANT_PREFIXED => CONSONANT,
            s::VOWEL_INDEPENDENT | s::VOWEL => VOWEL,
            s::VOWEL_DEPENDENT | s::PURE_KILLER => MATRA,
            s::NUKTA => NUKTA,
            s::VIRAMA | s::INVISIBLE_STACKER => HALANT,
            s::NON_JOINER => NON_JOINER,
            s::JOINER => JOINER,
            s::BINDU if r.category() == gc::LO => VOWEL,
            s::BINDU | s::VISARGA | s::SYLLABLE_MODIFIER | s::GEMINATION_MARK => MODIFIER,
            s::CANTILLATION_MARK | s::TONE_MARK => VEDIC,
            s::CONSONANT_PLACEHOLDER | s::NUMBER => PLACEHOLDER,
            s::CONSONANT_PRECEDING_REPHA => REPHA,
            s::CONSONANT_MEDIAL => MEDIAL,
            s::AVAGRAHA => SYMBOL,
            _ if it.c == 0x25cc || it.c == 0xa0 => PLACEHOLDER,
            _ => OTHER,
        };
        it.order = match it.category {
            MATRA => sign(it.c, r.positional(), script),
            MEDIAL => order::AFTER_BELOW,
            MODIFIER | VEDIC => if it.c == 0xb01 { order::BEFORE_BELOW } else { order::MODIFIER },
            _ => 0,
        };
    }
}
/// The reordering classes of vowel signs, as the specification of each script lists them.
fn sign(c: u32, position: u8, script: &Script) -> u8 {
    use order::*;
    if matches!(position, p::LEFT) {
        return BEFORE_HALF;
    }
    match script.first {
        0x900 => AFTER_BELOW,
        0x980 => if position == p::BOTTOM { AFTER_BELOW } else { AFTER_POST },
        0xa00 => if matches!(c, 0xa47 | 0xa48 | 0xa4b | 0xa4c) { AFTER_BELOW } else { AFTER_POST },
        0xa80 => if position == p::TOP { AFTER_BELOW } else { AFTER_POST },
        0xb00 => match position { p::TOP | p::TOP_LEFT => AFTER_MAIN, p::BOTTOM => AFTER_BELOW, _ => AFTER_POST },
        0xb80 => if c == 0xbc0 { AFTER_BELOW } else { AFTER_POST },
        0xc00 => if matches!(c, 0xc43 | 0xc44 | 0xc62 | 0xc63) { AFTER_BELOW } else { BEFORE_BELOW },
        0xc80 => if matches!(c, 0xcc3 | 0xcc4 | 0xcd5 | 0xcd6) { AFTER_BELOW } else { BEFORE_BELOW },
        _ => AFTER_POST,
    }
}

fn consonant(it: &Item) -> bool {
    matches!(it.category, CONSONANT | RA | VOWEL | PLACEHOLDER | MEDIAL)
}
fn joiner(it: &Item) -> bool {
    matches!(it.category, NON_JOINER | JOINER)
}

/// Find the syllables. The ones that begin with a mark are broken, and get the sign of a missing letter.
/// It says where the next one begins, and whether this one is broken.
pub(crate) fn syllable(items: &[Item], from: usize) -> (usize, bool) {
    let at = |i: usize| items.get(i).map_or(OTHER, |it| it.category);
    let mut i = from;
    if at(i) == REPHA { i += 1; }
    let skip = |mut i: usize, what: &[u8]| {
        while what.contains(&at(i)) { i += 1; }
        i
    };
    let begins = |c: u8| matches!(c, CONSONANT | RA | VOWEL | PLACEHOLDER);
    let mut whole = false;
    if at(i) == SYMBOL {
        i = skip(i + 1, &[NUKTA]);
        whole = true;
    } else if begins(at(i)) {
        whole = true;
        loop {
            i = skip(i + 1, &[NUKTA]);
            if at(i) == JOINER && at(i + 1) == NUKTA { i = skip(i + 1, &[NUKTA]); }
            if at(i) == MEDIAL { i += 1; }
            // A halant, with a joiner before or after it, and one more consonant.
            let mut j = i;
            if matches!(at(j), NON_JOINER | JOINER) && matches!(at(j + 1), HALANT | CONSONANT | RA) { j += 1; }
            if at(j) == HALANT {
                j += 1;
                // A non-joiner keeps the halant in sight, and what follows begins a syllable of its own.
                if at(j) == NON_JOINER { break; }
                if matches!(at(j), NON_JOINER | JOINER) { j += 1; }
                if at(j) == NUKTA { j += 1; }
            } else if !(j > i && at(i) == JOINER && matches!(at(from), VOWEL)) {
                break;
            }
            if !matches!(at(j), CONSONANT | RA) && !(at(j) == VOWEL && at(from) == RA && i == from + 1) {
                break;
            }
            i = j;
        }
    } else if !matches!(at(i), NUKTA | HALANT | MATRA | MODIFIER | VEDIC | MEDIAL) && i == from {
        return (i + 1, false);
    }
    // Vowel signs, each with a nukta and a halant, or a halant alone, and then what modifies the syllable.
    let first = i;
    loop {
        let mut j = i;
        while matches!(at(j), NON_JOINER | JOINER) { j += 1; }
        match at(j) {
            MATRA => {
                i = skip(j + 1, &[NUKTA]);
                if at(i) == HALANT { i += 1; }
            }
            HALANT if i == first => {
                i = j + 1;
                if matches!(at(i), NON_JOINER | JOINER) { i += 1; }
            }
            NUKTA | MEDIAL if !whole => i = j + 1,
            _ => break,
        }
    }
    loop {
        let mut j = i;
        if matches!(at(j), NON_JOINER | JOINER) { j += 1; }
        if !matches!(at(j), MODIFIER | VEDIC) { break; }
        i = j + 1;
    }
    (i.max(from + 1), !whole)
}

/// Put a syllable in the order in which its basic forms are made, and say which forms each part may take.
pub(crate) fn before(items: &mut [Item], plan: &Plan, budget: &Budget, script: &Script) {
    let n = items.len();
    let old = plan.old;
    // Which forms the font has for each consonant: it is asked with a halant, as the specification says.
    let halant = plan.face.find(script.first + 0x4d);
    for it in items.iter_mut().filter(|it| matches!(it.category, CONSONANT | RA | PLACEHOLDER | VOWEL)) {
        it.order = order::BASE;
        if let (Some(h), CONSONANT | RA) = (halant, it.category) {
            let (pair, older) = ([h, it.glyph], [it.glyph, h]);
            let has = |b: u32| plan.would(budget, b, &pair) || old && plan.would(budget, b, &older);
            // A Ra that may go before its base counts as one after it until it has gone.
            it.order = if has(bit::BLWF) { order::BELOW } else if has(bit::PSTF) || has(bit::PREF) { order::POST } else { order::BASE };
        }
    }

    let mut first = 0;
    let mut reph = false;
    if items[0].category == REPHA {
        (reph, first) = (true, 1);
    } else if n > 2 && items[0].category == RA && items[1].category == HALANT && !joiner(&items[2]) && items[2..].iter().any(|it| matches!(it.category, CONSONANT | RA | VOWEL | PLACEHOLDER))
        && plan.would(budget, bit::RPHF, &[items[0].glyph, items[1].glyph]) {
        (reph, first) = (true, 2);
    }

    // The base is the last consonant that has no form below or after another.
    let mut base = n;
    let mut below = false;
    let mut i = n;
    while i > first {
        i -= 1;
        let it = &items[i];
        if matches!(it.category, CONSONANT | RA | VOWEL | PLACEHOLDER) {
            base = i;
            if it.order != order::BELOW && (it.order != order::POST || below) {
                break;
            }
            below |= it.order == order::BELOW;
        } else if it.category == JOINER && i > first && items[i - 1].category == HALANT && base < n {
            // A joiner after a halant asks for the form of what is before it, and what is after it is the base.
            break;
        }
    }
    if base == n {
        if first > 0 && items[0].category != REPHA { (reph, first) = (false, 0); }
        base = (first..n).find(|&i| consonant(&items[i])).unwrap_or(first.min(n - 1));
    }

    for it in span(items, first, base) {
        if it.order != order::BEFORE_HALF { it.order = order::HALF; }
    }
    items[base].order = order::BASE;
    if reph {
        for it in &mut items[..first] { it.order = order::REPH; }
    }
    // An old font has its halants after the consonants whose forms they make.
    if old {
        if let Some(h) = (base + 1..n).find(|&i| items[i].category == HALANT) {
            let last = (h + 1..n).rev().find(|&i| matches!(items[i].category, CONSONANT | RA) || items[i].category == HALANT);
            if let Some(last) = last.filter(|&l| items[l].category != HALANT) {
                items[h..=last].rotate_left(1);
            }
        }
    }
    // Nuktas, halants, and joiners go with what they follow, and a halant between two consonants after the base with the second.
    let mut last = order::HALF;
    if reph { last = order::REPH; }
    for i in 0..n {
        let it = &items[i];
        if matches!(it.category, NUKTA | HALANT | NON_JOINER | JOINER) || it.order == 0 {
            let mut order = last;
            if it.category == HALANT && last == order::BEFORE_HALF {
                // A halant on a vowel sign that goes to the left stays where the sign was.
                order = items[..i].iter().rev().map(|o| o.order).find(|&o| o != order::BEFORE_HALF).unwrap_or(last);
            }
            items[i].order = order;
        } else if it.order != order::MODIFIER {
            last = it.order;
        }
    }
    let mut done = base;
    for i in base + 1..n {
        if matches!(items[i].category, CONSONANT | RA | MATRA) {
            if items[i].category != MATRA {
                let order = items[i].order;
                for it in &mut items[done + 1..i] {
                    if it.order < order::MODIFIER && it.category != MATRA { it.order = order; }
                }
            }
            done = i;
        }
    }
    let cluster = items.iter().map(|it| it.cluster).min().unwrap_or(0);
    let mut sorted: Vec<Item> = items.to_vec();
    sorted.sort_by_key(|it| it.order);
    items.copy_from_slice(&sorted);
    for it in items.iter_mut() { it.cluster = cluster; }

    // The forms that each part may take.
    let base = items.iter().position(|it| it.order == order::BASE).unwrap_or(0);
    let devanagari_old = old && script.first == 0x900;
    for (i, it) in items.iter_mut().enumerate() {
        it.mask |= match it.order {
            order::REPH => bit::RPHF,
            order::BEFORE_HALF => 0,
            order::HALF => bit::HALF | if script.below_before && !devanagari_old { bit::BLWF } else { 0 },
            _ if i == base => 0,
            _ => bit::BLWF | bit::ABVF | bit::PSTF,
        };
    }
    if devanagari_old {
        // There a Ra before the base takes its form below only when nothing asks for its half form.
        for i in 0..base.saturating_sub(1) {
            if items[i].category == RA && items[i + 1].category == HALANT && (i + 2 == base || items[i + 2].category != JOINER) {
                items[i].mask |= bit::BLWF;
                items[i + 1].mask |= bit::BLWF;
            }
        }
    }
    // One halant with a Ra after the base may become the form that goes before it.
    if plan.has(bit::PREF) {
        for i in base + 1..n.saturating_sub(1) {
            if plan.would(budget, bit::PREF, &[items[i].glyph, items[i + 1].glyph]) {
                items[i].mask |= bit::PREF;
                items[i + 1].mask |= bit::PREF;
                break;
            }
        }
    }
    // A non-joiner after a halant keeps it in sight.
    for i in 0..n {
        if items[i].category == NON_JOINER {
            let mut j = i;
            while j > 0 {
                j -= 1;
                items[j].mask &= !bit::HALF;
                if consonant(&items[j]) { break; }
            }
        }
    }
}

fn halant(it: &Item) -> bool {
    it.category == HALANT && it.flags & flag::LIGATED == 0
}

/// Put the parts to their places that depend on which forms the font made.
pub(crate) fn after(items: &mut [Item], plan: &Plan, script: &Script, word_begins: bool) {
    let n = items.len();
    // The base may have become one with what was before it.
    let mut base = items.iter().position(|it| it.order >= order::BASE).unwrap_or(n);
    if base < n && base > 0 && items[base].order > order::BASE { base -= 1; }
    if base == n && base > 0 && joiner(&items[base - 1]) { base -= 1; }
    while base > 0 && base < n && matches!(items[base].category, NUKTA | HALANT) { base -= 1; }
    let pref = (base + 1..n).find(|&i| items[i].mask & bit::PREF != 0 && items[i].flags & flag::LIGATED != 0 && items[i].flags & flag::SUBSTITUTED != 0);

    // After the last halant that is seen, and the joiner that follows it.
    let place = |items: &[Item], base: usize, from: usize| {
        let mut at = base.min(n).checked_sub(1)?;
        while at > from && !(items[at].category == MATRA || halant(&items[at])) { at -= 1; }
        if halant(&items[at]) && items[at].order != order::BEFORE_HALF {
            if at + 1 < n && joiner(&items[at + 1]) { at += 1; }
            Some(at + 1)
        } else {
            None
        }
    };
    let signs = items.iter().take_while(|it| it.order == order::REPH).count();
    let end = signs + items[signs..].iter().take_while(|it| it.order == order::BEFORE_HALF).count();
    if end > signs && base > signs {
        let to = place(items, base, signs).or(script.beside.then_some(base)).filter(|&to| to > end);
        if let Some(to) = to {
            items[signs..to].rotate_left(end - signs);
        }
    }

    // The reph. It is moved only when the font made one.
    let reph = items[0].order == order::REPH && (items[0].category == REPHA) != (items[0].flags & flag::LIGATED != 0) && n > 1 && items[1].order != order::REPH;
    if reph {
        let to = 'found: {
            if script.reph != order::AFTER_POST {
                let mut i = 1;
                while i < base && !halant(&items[i]) { i += 1; }
                if i < base {
                    if i + 1 < base && joiner(&items[i + 1]) { i += 1; }
                    break 'found i;
                }
                if script.reph == order::AFTER_MAIN {
                    let mut i = base;
                    while i + 1 < n && items[i + 1].order <= order::AFTER_MAIN { i += 1; }
                    if i < n { break 'found i; }
                }
                if script.reph == order::BEFORE_POST || script.reph == order::AFTER_BELOW || script.reph == order::BEFORE_BELOW {
                    let mut i = base;
                    while i + 1 < n && !(items[i + 1].order > script.reph) { i += 1; }
                    if i < n { break 'found i; }
                }
            }
            // To the end, but before what modifies the syllable.
            let mut i = n - 1;
            while i > 0 && items[i].order == order::MODIFIER { i -= 1; }
            // A reph after a vowel sign with a halant goes before that halant.
            if halant(&items[i]) && span(items, base + 1, i).iter().any(|it| it.category == MATRA) { i -= 1; }
            i
        };
        items[..=to].rotate_left(1);
        if base > 0 && base <= to { base -= 1; }
    }

    // A Ra that the font gave the form that goes before its base.
    if let Some(from) = pref {
        if items[from].flags & flag::MULTIPLIED == 0 {
            let to = place(items, base, 0).unwrap_or(base);
            if to < from { items[to..=from].rotate_right(1); }
        }
    }

    if items[0].order == order::BEFORE_HALF && word_begins && plan.has(bit::INIT) {
        items[0].mask |= bit::INIT;
    }
}
