//! Where a long text is cut, so that each piece of it is shaped as it is in the whole.
//!
//! A piece is shaped together with some text on both sides of it, whose glyphs are then left out. So what a rule looks at beside
//! a letter is there: the letters that it joins, a pair that is moved closer, and the word around it.

use core::ops::Range;

use crate::unicode::{self, joining, syllabic};

/// At most so many bytes are shaped at a time. A text that is no longer than this is one piece.
pub(crate) const MOST: usize = 1024;
/// How much there is beside a piece: at least the first, and up to the second where a word begins or ends by then.
const LEAST: usize = 48;
const BESIDE: usize = 192;
/// How far back from where it has to end a piece looks for a better place.
const BACK: usize = 320;

pub(crate) struct Piece {
    /// What is shaped.
    pub with: Range<usize>,
    /// What of that is the piece.
    pub own: Range<usize>,
}

pub(crate) fn pieces(text: &str) -> impl Iterator<Item = Piece> + '_ {
    let mut from = 0;
    core::iter::from_fn(move || {
        if from >= text.len() { return None; }
        let begin = if from == 0 { 0 } else { best(text, from.saturating_sub(BESIDE), from.saturating_sub(LEAST), true, from) };
        let (to, end) = if text.len() - begin <= MOST { (text.len(), text.len()) } else {
            let most = begin + MOST;
            let to = best(text, most - BESIDE - BACK, most - BESIDE, true, from);
            (to, best(text, to + LEAST, to + BESIDE, false, from))
        };
        let own = from..to;
        from = to;
        Some(Piece { with: begin..end, own })
    })
}

/// The best place for a cut from `low` to `high`, and of equal ones the last or the first. `from` is where a piece begins.
fn best(text: &str, low: usize, high: usize, last: bool, from: usize) -> usize {
    let mut found = (u8::MAX, low);
    let mut look = |at: usize| {
        let seam = seam(text, at, from);
        if seam < found.0 { found = (seam, at); }
        seam == 0
    };
    let places = (low..=high).filter(|&at| text.is_char_boundary(at));
    if last { let _ = places.rev().any(&mut look); } else { let _ = { places }.any(&mut look); }
    found.1
}

/// What a cut before the byte `at` parts: 0 for two words, 1 for two letters that have nothing to do with each other, 2 for two
/// that are joined, and 3 for what is one letter or one syllable.
fn seam(text: &str, at: usize, from: usize) -> u8 {
    let (Some(a), Some(b)) = (text[..at].chars().next_back(), text[at..].chars().next()) else { return 0 };
    if a == ' ' && !unicode::of(b.into()).is_mark() { return 0; }
    let (last, next) = (unicode::of(a.into()), unicode::of(b.into()));
    let on_next = matches!(last.syllabic(), syllabic::CONSONANT_PRECEDING_REPHA | syllabic::CONSONANT_PREFIXED | syllabic::CONSONANT_WITH_STACKER | syllabic::INVISIBLE_STACKER | syllabic::VIRAMA);
    // A vowel or an end of a Korean syllable, and the vowel signs of Thai and Lao that change the marks before them.
    let on_last = matches!(b, '\u{1160}'..='\u{11ff}' | '\u{d7b0}'..='\u{d7fb}' | '\u{e33}' | '\u{eb3}');
    if next.is_mark() || next.ignorable() || last.ignorable() || next.modifier() || last.class() == 9 || on_next || on_last || parts_a_flag(text, at, from) { return 3; }
    let before = text[..at].chars().rev().take(32).map(|c| unicode::of(c.into()).joining()).find(|&j| j != joining::TRANSPARENT).unwrap_or(joining::NONE);
    let joined = matches!(before, joining::DUAL | joining::LEFT | joining::CAUSING) && matches!(next.joining(), joining::DUAL | joining::RIGHT | joining::CAUSING);
    if joined { 2 } else { 1 }
}

/// Flags are pairs of letters. They are counted from where the piece begins, which never is inside of one.
fn parts_a_flag(text: &str, at: usize, from: usize) -> bool {
    let letter = |c: &char| matches!(c, '\u{1f1e6}'..='\u{1f1ff}');
    let count = if at > from { text[from..at].chars().rev().take_while(letter).count() } else { text[at..from].chars().take_while(letter).count() };
    count % 2 == 1 && text[at..].chars().next().as_ref().is_some_and(letter)
}

#[cfg(test)]
mod tests {
    extern crate std;
    use super::*;
    use std::string::String;

    fn cuts(text: &str) -> std::vec::Vec<usize> {
        let (mut all, mut end) = (std::vec::Vec::new(), 0);
        for p in pieces(text) {
            assert!(p.own.start == end && p.own.end > p.own.start && p.with.start <= p.own.start && p.own.end <= p.with.end && p.with.len() <= MOST, "{:?} in {:?}", p.own, p.with);
            assert!(p.with.start == 0 || p.own.start - p.with.start >= LEAST - 3, "{:?} in {:?}", p.own, p.with);
            assert!(p.with.end == text.len() || p.with.end - p.own.end >= LEAST, "{:?} in {:?}", p.own, p.with);
            end = p.own.end;
            all.push(end);
        }
        assert_eq!(end, text.len());
        all.pop();
        all
    }

    #[test]
    fn a_text_is_cut_where_nothing_goes_over_the_cut() {
        assert!(cuts(&"a".repeat(MOST)).is_empty());
        let at = |text: &str, good: fn(char, char) -> bool| {
            let all = cuts(text);
            assert!(all.len() > 3);
            for at in all {
                let (a, b) = (text[..at].chars().next_back().unwrap(), text[at..].chars().next().unwrap());
                assert!(good(a, b), "between {a:?} and {b:?}");
            }
        };
        at(&"some words of a text ".repeat(300), |a, _| a == ' ');
        // Letters that join on both sides, but for an alef now and then.
        at(&"بسمنتيا".repeat(500), |a, _| a == 'ا');
        // One word without an end: its letters stay with their marks.
        at(&"بّس\u{64e}م".repeat(700), |_, b| !matches!(b, '\u{651}' | '\u{64e}'));
        at(&"क्षत्रिय".repeat(300), |a, b| a != '\u{94d}' && !matches!(b, '\u{94d}' | '\u{93f}'));
        at(&"ក្សត្រិយ៍".repeat(300), |a, b| a != '\u{17d2}' && !matches!(b, '\u{17d2}' | '\u{17b7}' | '\u{17cd}'));
        at(&"\u{1112}\u{1161}\u{11ab}".repeat(600), |_, b| b == '\u{1112}');
        at(&"x\u{1f1eb}\u{1f1f7}\u{1f1e9}\u{1f1ea}\u{1f1ef}\u{1f1f5}".repeat(200), |a, _| !matches!(a, '\u{1f1eb}' | '\u{1f1e9}' | '\u{1f1ef}'));
        let flags: String = "\u{1f1eb}\u{1f1f7}".repeat(900);
        for p in pieces(&flags) { assert!(p.own.start % 8 == 0 && p.with.start % 8 == 0 && p.with.end % 8 == 0); }
    }

    #[test]
    fn a_text_that_has_no_good_place_is_cut_all_the_same() {
        for c in ["\u{301}", "\u{200d}", "\u{94d}", "\u{1f1eb}", "\u{11a8}"] {
            for n in [1000, 1025, 1500, 5003] { cuts(&c.repeat(n)); }
        }
    }
}
