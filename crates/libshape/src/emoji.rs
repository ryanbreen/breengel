//! Which parts of a text are to be seen as pictures in color, by Unicode's UTS #51 (section 1.4.9 and its data).

use alloc::vec::Vec;
use core::ops::Range;

use crate::unicode::of;

const JOINER: char = '\u{200d}';
const TEXT: char = '\u{fe0e}';
const PICTURE: char = '\u{fe0f}';
const KEYCAP: char = '\u{20e3}';

fn flag(c: char) -> bool {
    matches!(c, '\u{1f1e6}'..='\u{1f1ff}')
}

/// The emoji of `text`, each with everything that belongs to it: a selector, a color of skin, the two letters of a flag, a
/// key's cap, and what a joiner joins to it. A character that is a letter or a sign unless it is asked for as a picture is there only when it
/// is. What is given here is best drawn by a font with colors, all of one part by the same one.
pub fn emoji(text: &str) -> Vec<Range<usize>> {
    let mut all = Vec::new();
    // Nothing below these is an emoji by itself, and digits are only with a cap, which is above them.
    if text.chars().all(|c| c < '\u{203c}' && c != '\u{a9}' && c != '\u{ae}') {
        return all;
    }
    let mut from = 0;
    while let Some(c) = text[from..].chars().next() {
        match one(&text[from..]) {
            Some(len) => {
                all.push(from..from + len);
                from += len;
            }
            None => from += c.len_utf8(),
        }
    }
    all
}

/// How long the emoji is that `text` begins with.
fn one(text: &str) -> Option<usize> {
    let (mut len, mut shown) = part(text)?;
    while let Some(after) = text[len..].strip_prefix(JOINER) {
        let Some((more, _)) = part(after) else { break };
        len += JOINER.len_utf8() + more;
        shown = true;
    }
    shown.then_some(len)
}

/// The length of one part of it, and whether it is a picture by itself.
fn part(text: &str) -> Option<(usize, bool)> {
    let mut rest = text.chars();
    let first = rest.next()?;
    let len = first.len_utf8();
    let next = rest.next();
    if flag(first) {
        return next.filter(|&c| flag(c)).map(|c| (len + c.len_utf8(), true));
    }
    if matches!(first, '0'..='9' | '#' | '*') {
        let (selector, cap) = if next == Some(PICTURE) { (PICTURE.len_utf8(), rest.next()) } else { (0, next) };
        return (cap == Some(KEYCAP)).then_some((len + selector + KEYCAP.len_utf8(), true));
    }
    let kind = of(first.into());
    if !kind.pictographic() && !kind.emoji() {
        return None;
    }
    Some(match next {
        Some(TEXT) => (len + TEXT.len_utf8(), false),
        Some(PICTURE) => match rest.next() {
            // Older text has the selector before the color of the skin too.
            Some(c) if c == KEYCAP || of(c.into()).modifier() => (len + PICTURE.len_utf8() + c.len_utf8(), true),
            _ => (len + PICTURE.len_utf8(), true),
        },
        Some(c) if of(c.into()).modifier() => (len + c.len_utf8(), true),
        Some('\u{e0020}'..='\u{e007e}') => {
            let tags = text[len..].chars().take_while(|c| matches!(c, '\u{e0020}'..='\u{e007e}')).count() * 4;
            if text[len + tags..].starts_with('\u{e007f}') { (len + tags + 4, true) } else { (len, kind.emoji()) }
        }
        _ => (len, kind.emoji()),
    })
}

#[cfg(test)]
mod tests {
    use super::emoji;

    #[test]
    fn a_picture_has_all_that_belongs_to_it() {
        let parts = |t: &str| emoji(t).iter().map(|r| t[r.clone()].chars().count()).collect::<alloc::vec::Vec<_>>();
        assert!(parts("a 1 # \u{a9} \u{2764} \u{2192} \u{65e5}").is_empty());
        assert_eq!(parts("\u{1f600}\u{1f600}x\u{2764}\u{fe0f}"), [1, 1, 2]);
        assert_eq!(parts("\u{1f600}\u{fe0e}"), [0usize; 0]);
        assert_eq!(parts("\u{1f44d}\u{1f3fd}1\u{fe0f}\u{20e3}"), [2, 3]);
        assert_eq!(parts("\u{1f1eb}\u{1f1f7}\u{1f1e9}\u{1f1ea}\u{1f1e9}"), [2, 2]);
        assert_eq!(parts("\u{1f469}\u{200d}\u{2764}\u{fe0f}\u{200d}\u{1f468}\u{200d}x"), [6]);
        assert_eq!(parts("\u{1f3f4}\u{e0067}\u{e0062}\u{e0073}\u{e0063}\u{e0074}\u{e007f}\u{1f3f4}\u{e0067}"), [7, 1]);
    }
}
