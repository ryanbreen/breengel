//! What the Unicode Character Database says of a character. `unicode.py` makes `unicode.bin` from its files: eight lengths,
//! then the names of the scripts, the records, an index of blocks, the blocks of 128 numbers of records, the canonical
//! decompositions, the pairs that compose, the mirrored characters, and the brackets.

static DATA: &[u8] = include_bytes!("unicode.bin");

const PARTS: usize = 8;
const SIZES: [usize; PARTS] = {
    let mut sizes = [0; PARTS];
    let mut i = 0;
    while i < PARTS {
        sizes[i] = word(DATA, i * 4) as usize;
        i += 1;
    }
    sizes
};
const fn word(data: &[u8], at: usize) -> u32 {
    data[at] as u32 | (data[at + 1] as u32) << 8 | (data[at + 2] as u32) << 16 | (data[at + 3] as u32) << 24
}
const fn start(part: usize) -> usize {
    let mut at = PARTS * 4;
    let mut i = 0;
    while i < part {
        at += SIZES[i];
        i += 1;
    }
    at
}
const SCRIPTS: usize = start(0);
const RECORDS: usize = start(1);
const INDEX: usize = start(2);
const BLOCKS: usize = start(3);

/// The properties of a character.
#[derive(Clone, Copy)]
pub(crate) struct Record(&'static [u8]);

/// The general categories that are asked for, by their places in `unicode.py`.
pub(crate) mod gc {
    pub const UNASSIGNED: u8 = 0;
    pub const LO: u8 = 5;
    pub const MN: u8 = 6;
    pub const MC: u8 = 7;
    pub const ME: u8 = 8;
    pub const PO: u8 = 18;
    pub const SC: u8 = 20;
    pub const SO: u8 = 22;
    pub const ZS: u8 = 23;
}
/// The joining types of Arabic and its kin.
pub(crate) mod joining {
    pub const NONE: u8 = 0;
    pub const CAUSING: u8 = 1;
    pub const DUAL: u8 = 2;
    pub const LEFT: u8 = 3;
    pub const RIGHT: u8 = 4;
    pub const TRANSPARENT: u8 = 5;
}
pub(crate) mod syllabic {
    pub const AVAGRAHA: u8 = 1;
    pub const BINDU: u8 = 2;
    pub const BRAHMI_JOINING_NUMBER: u8 = 3;
    pub const CANTILLATION_MARK: u8 = 4;
    pub const CONSONANT: u8 = 5;
    pub const CONSONANT_DEAD: u8 = 6;
    pub const CONSONANT_FINAL: u8 = 7;
    pub const CONSONANT_HEAD_LETTER: u8 = 8;
    pub const CONSONANT_INITIAL_POSTFIXED: u8 = 9;
    pub const CONSONANT_KILLER: u8 = 10;
    pub const CONSONANT_MEDIAL: u8 = 11;
    pub const CONSONANT_PLACEHOLDER: u8 = 12;
    pub const CONSONANT_PRECEDING_REPHA: u8 = 13;
    pub const CONSONANT_PREFIXED: u8 = 14;
    pub const CONSONANT_SUBJOINED: u8 = 15;
    pub const CONSONANT_SUCCEEDING_REPHA: u8 = 16;
    pub const CONSONANT_WITH_STACKER: u8 = 17;
    pub const GEMINATION_MARK: u8 = 18;
    pub const INVISIBLE_STACKER: u8 = 19;
    pub const JOINER: u8 = 20;
    pub const MODIFYING_LETTER: u8 = 21;
    pub const NON_JOINER: u8 = 22;
    pub const NUKTA: u8 = 23;
    pub const NUMBER: u8 = 24;
    pub const NUMBER_JOINER: u8 = 25;
    pub const PURE_KILLER: u8 = 26;
    pub const REGISTER_SHIFTER: u8 = 27;
    pub const REORDERING_KILLER: u8 = 28;
    pub const SYLLABLE_MODIFIER: u8 = 29;
    pub const TONE_LETTER: u8 = 30;
    pub const TONE_MARK: u8 = 31;
    pub const VIRAMA: u8 = 32;
    pub const VISARGA: u8 = 33;
    pub const VOWEL: u8 = 34;
    pub const VOWEL_DEPENDENT: u8 = 35;
    pub const VOWEL_INDEPENDENT: u8 = 36;
}
pub(crate) mod positional {
    pub const NA: u8 = 0;
    pub const RIGHT: u8 = 1;
    pub const LEFT: u8 = 2;
    pub const VISUAL_LEFT: u8 = 3;
    pub const LEFT_RIGHT: u8 = 4;
    pub const TOP: u8 = 5;
    pub const BOTTOM: u8 = 6;
    pub const TOP_BOTTOM: u8 = 7;
    pub const TOP_BOTTOM_RIGHT: u8 = 8;
    pub const TOP_BOTTOM_LEFT: u8 = 9;
    pub const TOP_RIGHT: u8 = 10;
    pub const TOP_LEFT: u8 = 11;
    pub const TOP_LEFT_RIGHT: u8 = 12;
    pub const BOTTOM_LEFT: u8 = 13;
    pub const BOTTOM_RIGHT: u8 = 14;
    pub const OVERSTRUCK: u8 = 15;
}

pub(crate) fn of(c: u32) -> Record {
    let c = if c < 0x11_0000 { c as usize } else { 0xfffd };
    let half = |at: usize| usize::from(DATA[at]) | usize::from(DATA[at + 1]) << 8;
    let block = half(INDEX + c / 128 * 2);
    let record = half(BLOCKS + (block * 128 + c % 128) * 2);
    Record(&DATA[RECORDS + record * 8..RECORDS + record * 8 + 8])
}

impl Record {
    pub fn script(self) -> Script {
        Script(self.0[0])
    }
    pub fn category(self) -> u8 {
        self.0[1]
    }
    /// A mark: nonspacing, spacing, or enclosing.
    pub fn is_mark(self) -> bool {
        (gc::MN..=gc::ME).contains(&self.0[1])
    }
    pub fn class(self) -> u8 {
        self.0[2]
    }
    pub fn joining(self) -> u8 {
        self.0[3]
    }
    pub fn syllabic(self) -> u8 {
        self.0[4]
    }
    pub fn positional(self) -> u8 {
        self.0[5]
    }
    pub fn bidi(self) -> u8 {
        self.0[6]
    }
    /// It is not seen when a font has nothing for it.
    pub fn ignorable(self) -> bool {
        self.0[7] & 1 != 0
    }
    pub fn pictographic(self) -> bool {
        self.0[7] & 2 != 0
    }
    pub fn emoji(self) -> bool {
        self.0[7] & 4 != 0
    }
    pub fn selector(self) -> bool {
        self.0[7] & 8 != 0
    }
    pub fn modifier(self) -> bool {
        self.0[7] & 16 != 0
    }
}

/// A script of Unicode.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Script(u8);
impl Script {
    /// Of no script: digits, spaces, and most punctuation.
    pub const COMMON: Self = Self(0);
    /// A mark that has the script of what it is on.
    pub const INHERITED: Self = Self(1);
    pub const UNKNOWN: Self = Self(2);

    /// The script that Unicode gives a character.
    pub fn of(c: char) -> Self {
        of(c.into()).script()
    }
    /// By its four letters of ISO 15924, as `Arab`.
    pub fn named(tag: &[u8; 4]) -> Option<Self> {
        DATA[SCRIPTS..RECORDS].chunks_exact(4).position(|t| t == tag).map(|i| Self(i as u8))
    }
    /// Its four letters.
    pub fn name(self) -> [u8; 4] {
        let at = SCRIPTS + usize::from(self.0) * 4;
        [DATA[at], DATA[at + 1], DATA[at + 2], DATA[at + 3]]
    }
    /// It is for characters that are used with every script.
    pub fn is_shared(self) -> bool {
        self.0 < 2
    }
    /// Its text runs from right to left.
    pub fn is_right_to_left(self) -> bool {
        const TAGS: [&[u8; 4]; 37] = [
            b"Adlm", b"Arab", b"Armi", b"Avst", b"Chrs", b"Cprt", b"Elym", b"Gara", b"Hatr", b"Hebr", b"Hung", b"Khar", b"Lydi", b"Mand", b"Mani", b"Mend", b"Merc", b"Mero", b"Narb", b"Nbat",
            b"Nkoo", b"Orkh", b"Ougr", b"Palm", b"Phli", b"Phlp", b"Phnx", b"Prti", b"Rohg", b"Samr", b"Sarb", b"Sidt", b"Sogd", b"Sogo", b"Syrc", b"Thaa", b"Yezi",
        ];
        let name = self.name();
        TAGS.iter().any(|t| **t == name)
    }
}
impl core::fmt::Debug for Script {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        self.name().iter().try_for_each(|&b| core::fmt::Write::write_char(f, b as char))
    }
}

/// What kind of character it is, in short: `l` for a letter with a case, `o` for another one, `m` for a mark that takes no room, `M` for one
/// that does, `n` for a number, `p` for punctuation, `s` for a symbol, `z` for a space, and `c` for what is not seen or not there.
pub fn category(c: char) -> u8 {
    match of(c.into()).category() {
        1..=3 => b'l',
        4 | 5 => b'o',
        6 | 8 => b'm',
        7 => b'M',
        9..=11 => b'n',
        12..=18 => b'p',
        19..=22 => b's',
        23..=25 => b'z',
        _ => b'c',
    }
}
/// A letter, or a mark that belongs to one.
pub(crate) fn letter(c: u32) -> bool {
    matches!(of(c).category(), 1..=8)
}

/// Find `key` in a part whose entries are `words` words, in the order of their first words.
fn find(part: usize, words: usize, key: &[u32]) -> Option<usize> {
    let (base, size) = (start(part), words * 4);
    let (mut low, mut high) = (0, SIZES[part] / size);
    while low < high {
        let middle = (low + high) / 2;
        let at = base + middle * size;
        let order = key.iter().enumerate().map(|(i, k)| word(DATA, at + i * 4).cmp(k)).find(|o| o.is_ne());
        match order {
            None => return Some(at),
            Some(core::cmp::Ordering::Less) => low = middle + 1,
            Some(_) => high = middle,
        }
    }
    None
}

const HANGUL: u32 = 0xac00;
const LEADING: u32 = 0x1100;
const VOWEL: u32 = 0x1161;
const TRAILING: u32 = 0x11a7;

/// The canonical decomposition of a character, by one step. The second is 0 where it is one character.
pub(crate) fn decomposed(c: u32) -> Option<(u32, u32)> {
    if let s @ 0..=11_171 = c.wrapping_sub(HANGUL) {
        return Some(if s % 28 == 0 { (LEADING + s / 588, VOWEL + s % 588 / 28) } else { (c - s % 28, TRAILING + s % 28) });
    }
    if c < 0xc0 {
        return None;
    }
    find(4, 3, &[c]).map(|at| (word(DATA, at + 4), word(DATA, at + 8)))
}
/// The character that two compose to.
pub(crate) fn composed(a: u32, b: u32) -> Option<u32> {
    if let (l @ 0..=18, v @ 0..=20) = (a.wrapping_sub(LEADING), b.wrapping_sub(VOWEL)) {
        return Some(HANGUL + (l * 21 + v) * 28);
    }
    if let (s @ 0..=11_171, t @ 1..=27) = (a.wrapping_sub(HANGUL), b.wrapping_sub(TRAILING)) {
        if s % 28 == 0 {
            return Some(a + t);
        }
    }
    find(5, 3, &[a, b]).map(|at| word(DATA, at + 8))
}
/// The character that looks like this one in a mirror, as `)` for `(`.
pub(crate) fn mirrored(c: u32) -> Option<u32> {
    find(6, 2, &[c]).map(|at| word(DATA, at + 4))
}
/// For a bracket the one that pairs with it, and whether it opens.
pub(crate) fn bracket(c: u32) -> Option<(u32, bool)> {
    find(7, 3, &[c]).map(|at| (word(DATA, at + 4), word(DATA, at + 8) == 1))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_table_says_what_unicode_says() {
        assert_eq!(Script::of('a').name(), *b"Latn");
        assert_eq!(Script::of('ا').name(), *b"Arab");
        assert_eq!(Script::of('क').name(), *b"Deva");
        assert_eq!(Script::of(' '), Script::COMMON);
        assert_eq!(Script::of('\u{301}'), Script::INHERITED);
        assert!(of(0x301).is_mark() && of(0x301).class() == 230);
        assert!(of(0x200d).ignorable() && of(0x1f600).pictographic() && of(0x1f600).emoji());
        assert_eq!(of(0x628).joining(), joining::DUAL);
        assert_eq!(of(0x94d).syllabic(), syllabic::VIRAMA);
        assert_eq!(of(0x93f).positional(), positional::LEFT);
        assert_eq!(decomposed(0xe9), Some((0x65, 0x301)));
        assert_eq!(composed(0x65, 0x301), Some(0xe9));
        // A composition that Unicode excludes.
        assert_eq!((decomposed(0x958), composed(0x915, 0x93c)), (Some((0x915, 0x93c)), None));
        assert_eq!((decomposed(0xac01), composed(0xac00, 0x11a8)), (Some((0xac00, 0x11a8)), Some(0xac01)));
        assert_eq!(mirrored(0x28), Some(0x29));
        assert_eq!(bracket(0x5d), Some((0x5b, false)));
        assert_eq!(of(0x10_ffff).category(), gc::UNASSIGNED);
        assert_eq!(syllabic::VOWEL_INDEPENDENT, of(0x905).syllabic());
        assert_eq!(positional::OVERSTRUCK, of(0x1cd4).positional());
    }
}
