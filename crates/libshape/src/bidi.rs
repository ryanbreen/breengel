//! Text that runs both ways: the Unicode Bidirectional Algorithm (Unicode Standard Annex #9), and the parts of a text that
//! have one script (Unicode Standard Annex #24). The rules are named in the comments as the annex names them.

use alloc::vec::Vec;
use core::ops::Range;

use crate::unicode::{self, Script};

/// The classes of characters, by their places in `unicode.py`.
mod class {
    pub const L: u8 = 0;
    pub const R: u8 = 1;
    pub const AL: u8 = 2;
    pub const EN: u8 = 3;
    pub const ES: u8 = 4;
    pub const ET: u8 = 5;
    pub const AN: u8 = 6;
    pub const CS: u8 = 7;
    pub const NSM: u8 = 8;
    pub const BN: u8 = 9;
    pub const B: u8 = 10;
    pub const S: u8 = 11;
    pub const WS: u8 = 12;
    pub const ON: u8 = 13;
    pub const LRE: u8 = 14;
    pub const LRO: u8 = 15;
    pub const RLE: u8 = 16;
    pub const RLO: u8 = 17;
    pub const PDF: u8 = 18;
    pub const LRI: u8 = 19;
    pub const RLI: u8 = 20;
    pub const FSI: u8 = 21;
    pub const PDI: u8 = 22;
}
use class::*;

/// The deepest level that a text can ask for, how many brackets may be open, and the level of what rule X9 removes.
const DEEPEST: u8 = 125;
const OPEN: usize = 63;
const REMOVED: u8 = 0xff;
/// No place in a text.
const NONE: usize = usize::MAX;

/// A part of a text with one direction and one script.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Run {
    /// Its bytes in the text.
    pub range: Range<usize>,
    /// How deep it is: an odd level runs from right to left.
    pub level: u8,
    pub script: Script,
}
impl Run {
    pub fn is_backward(&self) -> bool {
        self.level % 2 == 1
    }
}

/// The direction of each character of a text.
pub struct Levels {
    /// For each byte. It is empty where all of the text runs from left to right.
    levels: Vec<u8>,
    /// Where each paragraph ends, and its own level.
    paragraphs: Vec<(usize, u8)>,
}

impl Levels {
    /// Find them. `backward` says whether the paragraphs run from right to left; with `None` the first letter of each says so.
    pub fn new(text: &str, backward: Option<bool>) -> Self {
        let class = |c: char| unicode::of(c.into()).bidi();
        // Most texts have nothing that could run from right to left.
        if backward != Some(true) && text.chars().all(|c| (c as u32) < 0x590 || matches!(class(c), L | EN | ES | ET | CS | NSM | BN | S | WS | ON)) {
            return Self { levels: Vec::new(), paragraphs: Vec::from([(text.len(), 0)]) };
        }
        let mut made = Self { levels: Vec::with_capacity(text.len()), paragraphs: Vec::new() };
        let (mut first, mut rest) = (0, text.char_indices().peekable());
        let (mut classes, mut characters): (Vec<u8>, Vec<char>) = (Vec::new(), Vec::new());
        while let Some((at, c)) = rest.next() {
            classes.push(class(c));
            characters.push(c);
            let end = at + c.len_utf8();
            // P1. A line feed belongs to the carriage return before it.
            let ends = classes.last() == Some(&B) && !(c == '\r' && rest.peek().is_some_and(|n| n.1 == '\n'));
            if !ends && end < text.len() {
                continue;
            }
            let (base, levels) = resolve(&classes, |i| unicode::bracket(characters[i].into()), backward.map(u8::from));
            let mut last = base;
            for (level, c) in levels.iter().zip(&characters) {
                if *level != REMOVED { last = *level; }
                made.levels.resize(made.levels.len() + c.len_utf8(), last);
            }
            debug_assert_eq!(made.levels.len(), end);
            made.paragraphs.push((end, base));
            first = end;
            (classes.clear(), characters.clear());
        }
        if first == 0 {
            made.paragraphs.push((0, backward.map_or(0, u8::from)));
        }
        made
    }
    /// All of the text runs from left to right.
    pub fn is_plain(&self) -> bool {
        self.levels.is_empty()
    }
    /// The level of the character at a byte of the text, and that of the paragraph it is in.
    pub fn at(&self, byte: usize) -> u8 {
        self.levels.get(byte).copied().unwrap_or(0)
    }
    pub fn paragraph(&self, byte: usize) -> u8 {
        let i = self.paragraphs.partition_point(|p| p.0 <= byte).min(self.paragraphs.len() - 1);
        self.paragraphs[i].1
    }

    /// The parts of a text that are shaped by themselves, in the order of the text: each has one direction and one script.
    pub fn runs(&self, text: &str) -> Vec<Run> {
        let mut all: Vec<Run> = Vec::new();
        for (range, script) in scripts(text) {
            let mut from = range.start;
            while from < range.end {
                let level = self.at(from);
                let to = if self.levels.is_empty() { range.end } else { self.levels[from..range.end].iter().position(|&l| l != level).map_or(range.end, |n| from + n) };
                all.push(Run { range: from..to, level, script });
                from = to;
            }
        }
        all
    }

    /// The parts of one line, in the order in which they stand from left to right, with their levels. What ends the line of
    /// spaces, and what is before a tab, runs as the paragraph does.
    pub fn line(&self, text: &str, line: Range<usize>) -> Vec<(Range<usize>, u8)> {
        if self.levels.is_empty() || line.is_empty() {
            return Vec::from([(line, 0)]);
        }
        let base = self.paragraph(line.start);
        let mut all: Vec<(Range<usize>, u8)> = Vec::new();
        let put = |all: &mut Vec<(Range<usize>, u8)>, range: Range<usize>, level: u8| match all.last_mut() {
            Some(l) if l.1 == level => l.0.end = range.end,
            _ => all.push((range, level)),
        };
        // L1. The spaces wait until it is known what comes after them.
        let mut spaces = line.start;
        for (at, c) in text[line.clone()].char_indices() {
            let (at, class) = (line.start + at, unicode::of(c.into()).bidi());
            let end = at + c.len_utf8();
            match class {
                WS | FSI | LRI | RLI | PDI | LRE | RLE | LRO | RLO | PDF | BN => {}
                B | S => {
                    put(&mut all, spaces..end, base);
                    spaces = end;
                }
                _ => {
                    let mut from = spaces;
                    while from < end {
                        let level = self.at(from);
                        let to = self.levels[from..end].iter().position(|&l| l != level).map_or(end, |n| from + n);
                        put(&mut all, from..to, level);
                        from = to;
                    }
                    spaces = end;
                }
            }
        }
        if spaces < line.end {
            put(&mut all, spaces..line.end, base);
        }
        reorder(&mut all, |r| r.1);
        all
    }
}

/// Put the parts of a line, which are in the order of the text, in the order from left to right (L2).
pub fn reorder<T>(parts: &mut [T], level: impl Fn(&T) -> u8) {
    let Some(most) = parts.iter().map(&level).max() else { return };
    let least = parts.iter().map(&level).filter(|l| l % 2 == 1).min().unwrap_or(most + 1);
    // The parts move, so their levels are turned with them.
    let mut levels: Vec<u8> = parts.iter().map(&level).collect();
    for l in (least..=most).rev() {
        let mut from = 0;
        while from < levels.len() {
            let to = levels[from..].iter().position(|&v| v < l).map_or(levels.len(), |n| from + n);
            parts[from..to].reverse();
            levels[from..to].reverse();
            from = to + 1;
        }
    }
}

/// The level of a paragraph and those of its characters, whose classes are given, or `REMOVED`.
fn resolve(original: &[u8], bracket: impl Fn(usize) -> Option<(u32, bool)>, base: Option<u8>) -> (u8, Vec<u8>) {
    let n = original.len();
    // BD9. Where each isolate ends.
    let (mut ends, mut open) = (alloc::vec![NONE; n], Vec::new());
    for (i, &c) in original.iter().enumerate() {
        match c {
            LRI | RLI | FSI => open.push(i),
            PDI => if let Some(o) = open.pop() { ends[o] = i; },
            B => open.clear(),
            _ => {}
        }
    }
    // P2 and P3. The first letter that is in no isolate.
    let first = |from: usize, to: usize| {
        let mut i = from;
        while i < to {
            match original[i] {
                L => return 0,
                R | AL => return 1,
                LRI | RLI | FSI => i = ends[i].min(to),
                _ => i += 1,
            }
        }
        0
    };
    let base = base.unwrap_or_else(|| first(0, n));

    // X1 to X8. Each entry has a level, an override, and whether it is an isolate.
    let (mut classes, mut levels) = (original.to_vec(), alloc::vec![base; n]);
    let mut stack: Vec<(u8, u8, bool)> = Vec::from([(base, ON, false)]);
    let (mut lost_isolates, mut lost, mut isolates) = (0u32, 0u32, 0u32);
    for i in 0..n {
        let top = *stack.last().unwrap_or(&(base, ON, false));
        let next = |right: bool| if right { (top.0 + 1) | 1 } else { (top.0 + 2) & !1 };
        match original[i] {
            c @ (RLE | LRE | RLO | LRO) => {
                levels[i] = REMOVED;
                let level = next(matches!(c, RLE | RLO));
                if level <= DEEPEST && lost_isolates == 0 && lost == 0 {
                    stack.push((level, match c { RLO => R, LRO => L, _ => ON }, false));
                } else if lost_isolates == 0 {
                    lost += 1;
                }
            }
            c @ (RLI | LRI | FSI) => {
                levels[i] = top.0;
                if top.1 != ON { classes[i] = top.1; }
                let level = next(c == RLI || c == FSI && first(i + 1, ends[i].min(n)) == 1);
                if level <= DEEPEST && lost_isolates == 0 && lost == 0 {
                    isolates += 1;
                    stack.push((level, ON, true));
                } else {
                    lost_isolates += 1;
                }
            }
            PDI => {
                if lost_isolates > 0 {
                    lost_isolates -= 1;
                } else if isolates > 0 {
                    lost = 0;
                    while stack.pop().is_some_and(|s| !s.2) {}
                    isolates -= 1;
                }
                let top = *stack.last().unwrap_or(&(base, ON, false));
                levels[i] = top.0;
                if top.1 != ON { classes[i] = top.1; }
            }
            PDF => {
                levels[i] = REMOVED;
                if lost_isolates > 0 {
                } else if lost > 0 {
                    lost -= 1;
                } else if !top.2 && stack.len() > 1 {
                    stack.pop();
                }
            }
            BN => levels[i] = REMOVED,
            B => levels[i] = base,
            _ => {
                levels[i] = top.0;
                if top.1 != ON { classes[i] = top.1; }
            }
        }
    }

    // X9 and X10. The runs of one level, without what is removed, and then the sequences of them that isolates connect.
    let kept: Vec<usize> = (0..n).filter(|&i| levels[i] != REMOVED).collect();
    let mut runs: Vec<Range<usize>> = Vec::new();
    for (k, &i) in kept.iter().enumerate() {
        match runs.last_mut() {
            Some(r) if levels[kept[r.start]] == levels[i] => r.end = k + 1,
            _ => runs.push(k..k + 1),
        }
    }
    let explicit = levels.clone();
    let initiator = |i: usize| matches!(original[i], LRI | RLI | FSI);
    let mut run_of = alloc::vec![NONE; n];
    for (r, run) in runs.iter().enumerate() {
        run_of[kept[run.start]] = r;
    }
    let mut connected = alloc::vec![false; runs.len()];
    // A run goes on with the one that begins with the end of the isolate that it ends with.
    let following: Vec<usize> = runs.iter().map(|run| {
        let last = kept[run.end - 1];
        let next = if initiator(last) && ends[last] != NONE { run_of[ends[last]] } else { NONE };
        if next != NONE { connected[next] = true; }
        next
    }).collect();
    let mut sequence: Vec<usize> = Vec::new();
    for r in (0..runs.len()).filter(|&r| !connected[r]) {
        sequence.clear();
        let mut at = r;
        let mut end = runs[r].end;
        while at != NONE {
            sequence.extend(&kept[runs[at].clone()]);
            end = runs[at].end;
            at = following[at];
        }
        let level = explicit[sequence[0]];
        let side = |other: u8| if level.max(other) % 2 == 1 { R } else { L };
        let before = runs[r].start.checked_sub(1).map_or(base, |k| explicit[kept[k]]);
        let last = sequence[sequence.len() - 1];
        let after = if initiator(last) { base } else { kept.get(end).map_or(base, |&i| explicit[i]) };
        implicit(&sequence, original, &mut classes, &bracket, level, side(before), side(after));
        for &i in &sequence {
            // I1 and I2.
            levels[i] = level + match (level % 2, classes[i]) { (0, R) => 1, (0, AN | EN) => 2, (1, L | EN | AN) => 1, _ => 0 };
        }
    }
    (base, levels)
}

/// Rules W1 to N2, for one sequence of runs. `start` and `end` are the directions at its two sides.
fn implicit(sequence: &[usize], original: &[u8], classes: &mut [u8], bracket: &impl Fn(usize) -> Option<(u32, bool)>, level: u8, start: u8, end: u8) {
    // W1, W2, and W3, which need only what came before.
    let (mut before, mut strong) = (start, start);
    for &i in sequence {
        let mut c = classes[i];
        if c == NSM {
            c = if matches!(before, LRI | RLI | FSI | PDI) { ON } else { before };
        }
        before = c;
        match c {
            L | R | AL => strong = c,
            EN if strong == AL => c = AN,
            _ => {}
        }
        // What W1 looks back at is the class before W2 and W3, and those two see what W1 made.
        classes[i] = c;
    }
    for &i in sequence {
        if classes[i] == AL { classes[i] = R; }
    }
    // W4. One separator between two numbers.
    for k in 1..sequence.len().saturating_sub(1) {
        let (a, c, b) = (classes[sequence[k - 1]], classes[sequence[k]], classes[sequence[k + 1]]);
        if a == b && (a == EN && matches!(c, ES | CS) || a == AN && c == CS) {
            classes[sequence[k]] = a;
        }
    }
    // W5 and W6. The signs at a number.
    let mut k = 0;
    while k < sequence.len() {
        let from = k;
        while k < sequence.len() && classes[sequence[k]] == ET { k += 1; }
        if k > from {
            let number = from > 0 && classes[sequence[from - 1]] == EN || k < sequence.len() && classes[sequence[k]] == EN;
            for &i in &sequence[from..k] { classes[i] = if number { EN } else { ON }; }
        } else {
            k += 1;
        }
    }
    let mut strong = start;
    for &i in sequence {
        match classes[i] {
            ES | CS => classes[i] = ON,
            c @ (L | R) => strong = c,
            // W7.
            EN if strong == L => classes[i] = L,
            _ => {}
        }
    }
    let own = level % 2;
    let direction = |c: u8| match c { L => Some(L), R | EN | AN => Some(R), _ => None };
    // N0. Brackets go the way of what they hold.
    for (open, close) in pairs(sequence, classes, bracket) {
        let (mut mine, mut other) = (false, false);
        for d in sequence[open + 1..close].iter().filter_map(|&i| direction(classes[i])) {
            if d == own { mine = true; break } else { other = true; }
        }
        let to = if mine {
            own
        } else if other {
            sequence[..open].iter().rev().find_map(|&i| direction(classes[i])).unwrap_or(start)
        } else {
            continue;
        };
        for at in [open, close] {
            classes[sequence[at]] = to;
            for &i in sequence[at + 1..].iter().take_while(|&&i| original[i] == NSM) { classes[i] = to; }
        }
    }
    // N1 and N2. The rest goes as both of its sides do, or else as the text around it.
    let (mut before, mut k) = (start, 0);
    while k < sequence.len() {
        let from = k;
        while k < sequence.len() && direction(classes[sequence[k]]).is_none() { k += 1; }
        let after = sequence.get(k).and_then(|&i| direction(classes[i])).unwrap_or(end);
        let to = if before == after { before } else { own };
        for &i in &sequence[from..k] { classes[i] = to; }
        before = after;
        k += 1;
    }
}

/// BD16. The pairs of brackets, by their places in the sequence, in the order of the first of each.
fn pairs(sequence: &[usize], classes: &[u8], bracket: &impl Fn(usize) -> Option<(u32, bool)>) -> Vec<(usize, usize)> {
    let (mut open, mut all): (Vec<(u32, usize)>, _) = (Vec::new(), Vec::new());
    // Two of the brackets are also there under other numbers.
    let same = |c: u32| match c { 0x2329 => 0x3008, 0x232a => 0x3009, c => c };
    for (k, &i) in sequence.iter().enumerate() {
        if classes[i] != ON {
            continue;
        }
        match bracket(i) {
            None => {}
            Some((other, true)) => {
                if open.len() == OPEN {
                    return Vec::new();
                }
                open.push((opens(same(other)), k));
            }
            // For one that closes `bracket` names the one that opens.
            Some((other, false)) => {
                if let Some(at) = open.iter().rposition(|o| o.0 == same(other)) {
                    all.push((open[at].1, k));
                    open.truncate(at);
                }
            }
        }
    }
    all.sort_unstable();
    all
}
/// The bracket that opens what this one closes.
fn opens(close: u32) -> u32 {
    unicode::bracket(close).map_or(close, |b| b.0)
}

/// The parts of a text that have one script (Unicode Standard Annex #24). What is used with every script has that of what is
/// before it, or else after it, and a bracket that closes has that of the one that opens.
pub fn scripts(text: &str) -> Vec<(Range<usize>, Script)> {
    let mut all: Vec<(Range<usize>, Script)> = Vec::new();
    let mut open: Vec<(u32, Script)> = Vec::new();
    let mut now = Script::COMMON;
    for (at, c) in text.char_indices() {
        let mut script = Script::of(c);
        let pair = if script == Script::COMMON { unicode::bracket(c.into()) } else { None };
        if let Some((other, false)) = pair {
            if let Some(k) = open.iter().rposition(|o| o.0 == other) {
                script = open[k].1;
                open.truncate(k);
            }
        }
        if script.is_shared() || script == Script::UNKNOWN {
            script = now;
        }
        if let Some((_, true)) = pair {
            if open.len() == OPEN { open.remove(0); }
            open.push((c.into(), script));
        }
        let end = at + c.len_utf8();
        match all.last_mut() {
            Some(l) if l.1 == script => l.0.end = end,
            // Nothing had a script until now.
            Some(l) if l.1 == Script::COMMON => {
                *l = (l.0.start..end, script);
                open.iter_mut().for_each(|o| o.1 = script);
            }
            _ => all.push((at..end, script)),
        }
        now = script;
    }
    all
}

#[cfg(test)]
mod tests {
    extern crate std;
    use super::*;
    use std::string::String;
    use std::{println, vec};

    #[test]
    fn a_line_stands_as_it_is_read() {
        let text = "he said (שלום 123) and \u{2067}car ABC\u{2069}. ";
        let levels = Levels::new(text, None);
        assert_eq!((levels.paragraph(0), levels.is_plain()), (0, false));
        let seen: String = levels.line(text, 0..text.len()).into_iter().flat_map(|(r, l)| if l % 2 == 1 { text[r].chars().rev().collect::<Vec<_>>() } else { text[r].chars().collect() }).collect();
        assert_eq!(seen, "he said (123 םולש) and \u{2067}car ABC\u{2069}. ");
        assert!(Levels::new("plain text, 1 + 2", None).is_plain());
        assert_eq!(Levels::new("", Some(true)).paragraph(0), 1);
        // Each paragraph has a direction of its own.
        let two = Levels::new("abc\r\nאבג\nabc", None);
        assert_eq!([0, 4, 5, 12].map(|b| two.paragraph(b)), [0, 0, 1, 0]);
        // Spaces at the end of a line stand at the end of the paragraph's direction.
        let text = "אב abc ";
        assert_eq!(Levels::new(text, None).line(text, 0..text.len()), vec![(8..9, 1), (5..8, 2), (0..5, 1)]);
    }

    #[test]
    fn a_text_falls_into_its_scripts() {
        let names = |t: &str| -> Vec<(usize, [u8; 4])> { scripts(t).into_iter().map(|(r, s)| (r.end, s.name())).collect() };
        assert_eq!(names("(a) 1"), vec![(5, *b"Latn")]);
        assert_eq!(names("12"), vec![(2, *b"Zyyy")]);
        // The bracket that closes goes with the one that opens.
        assert_eq!(names("a (б) c"), vec![(3, *b"Latn"), (5, *b"Cyrl"), (8, *b"Latn")]);
        let text = "abc אבג";
        assert_eq!(Levels::new(text, None).runs(text).iter().map(|r| (r.range.clone(), r.level)).collect::<Vec<_>>(), vec![(0..4, 0), (4..10, 1)]);
    }

    /// Unicode's own tests, when `BIDI` names the folder that `BidiTest.txt` and `BidiCharacterTest.txt` are in.
    #[test]
    fn unicode_s_tests_hold() {
        let Some(folder) = std::env::var_os("BIDI").map(std::path::PathBuf::from) else { return };
        let names = ["L", "R", "AL", "EN", "ES", "ET", "AN", "CS", "NSM", "BN", "B", "S", "WS", "ON", "LRE", "LRO", "RLE", "RLO", "PDF", "LRI", "RLI", "FSI", "PDI"];
        let line = |classes: &[u8], levels: &[u8], base: u8| -> (Vec<u8>, Vec<usize>) {
            let mut levels = levels.to_vec();
            let mut ends = true;
            for i in (0..classes.len()).rev() {
                match classes[i] {
                    B | S => { levels[i] = base; ends = true; }
                    WS | LRI | RLI | FSI | PDI if ends => levels[i] = base,
                    _ if levels[i] == REMOVED => {}
                    _ => ends = false,
                }
            }
            let mut order: Vec<(usize, u8)> = levels.iter().copied().enumerate().filter(|l| l.1 != REMOVED).collect();
            reorder(&mut order, |o| o.1);
            (levels, order.into_iter().map(|o| o.0).collect())
        };
        let numbers = |s: &str| -> Vec<u8> { s.split_whitespace().map(|v| if v == "x" { REMOVED } else { v.parse().unwrap() }).collect() };
        let places = |s: &str| -> Vec<usize> { s.split_whitespace().map(|v| v.parse().unwrap()).collect() };
        let (mut levels, mut order, mut count) = (Vec::new(), Vec::new(), 0);
        for l in std::fs::read_to_string(folder.join("BidiTest.txt")).unwrap().lines() {
            if let Some(l) = l.strip_prefix("@Levels:") {
                levels = numbers(l);
            } else if let Some(l) = l.strip_prefix("@Reorder:") {
                order = places(l);
            } else if let Some((classes, bases)) = l.split_once(';').filter(|_| !l.starts_with(['#', '@'])) {
                let classes: Vec<u8> = classes.split_whitespace().map(|c| names.iter().position(|n| *n == c).unwrap() as u8).collect();
                let bases: u8 = bases.trim().parse().unwrap();
                for (bit, base) in [(1, None), (2, Some(0)), (4, Some(1))] {
                    if bases & bit != 0 {
                        let (base, made) = resolve(&classes, |_| None, base);
                        assert_eq!(line(&classes, &made, base), (levels.clone(), order.clone()), "{l} {bit}");
                        count += 1;
                    }
                }
            }
        }
        let mut characters = 0;
        for l in std::fs::read_to_string(folder.join("BidiCharacterTest.txt")).unwrap().lines().filter(|l| !l.starts_with('#') && !l.is_empty()) {
            let f: Vec<&str> = l.split(';').collect();
            let text: Vec<u32> = f[0].split_whitespace().map(|c| u32::from_str_radix(c, 16).unwrap()).collect();
            let classes: Vec<u8> = text.iter().map(|&c| unicode::of(c).bidi()).collect();
            let (base, made) = resolve(&classes, |i| unicode::bracket(text[i]), match f[1] { "0" => Some(0), "1" => Some(1), _ => None });
            assert_eq!(base.to_string(), f[2], "{l}");
            assert_eq!(line(&classes, &made, base), (numbers(f[3]), places(f[4])), "{l}");
            characters += 1;
        }
        println!("{count} sequences of classes, {characters} of characters");
    }
    use std::string::ToString;
}
