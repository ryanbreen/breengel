//! Reading the big-endian numbers of a font, which may be damaged or made to do harm.
//!
//! - Every read says `None` past the end, so that a wrong offset ends what it is for and nothing else.
//! - Every read is paid for. `Data` cannot be had without a `Budget`, and when that is spent every read says `None`. So a
//!   loop over what a font names ends, whatever the font says. A loop that reads nothing in its body goes through
//!   `Budget::count` or `Budget::each`, and `tests/source.rs` looks for one that does not.
//! - Every offset, count, and size is a `Num`, whose sums and products stop at the largest number.

use core::cell::Cell;
use core::cmp::Ordering;
use core::ops::{Add, Mul, Range, Sub};

/// What may still be done for one piece of text, one outline, or one font that is read. A unit is a read, a glyph that is
/// looked at, or a glyph or a number that is moved: a few billionths of a second.
pub(crate) struct Budget(Cell<u32>);
impl Budget {
    pub const fn new(units: u32) -> Self {
        Self(Cell::new(units))
    }
    /// Pay for `units`. `None` when there is not enough left, and then nothing is left for anybody.
    #[inline]
    pub fn spend(&self, units: usize) -> Option<()> {
        let left = self.0.get() as usize;
        self.0.set(left.saturating_sub(units) as u32);
        (left >= units).then_some(())
    }
    pub fn left(&self) -> u32 {
        self.0.get()
    }
    /// The numbers from 0 to `n`, each paid for. They end when the budget does.
    pub fn count(&self, n: impl Into<Num>) -> impl Iterator<Item = Num> + '_ {
        let n = n.into().0;
        (0..n).map_while(|i| self.spend(1).map(|()| Num(i))) // paid in each turn
    }
    /// Each of `all`, paid for.
    pub fn each<'b, I: IntoIterator + 'b>(&'b self, all: I) -> impl Iterator<Item = I::Item> + 'b {
        all.into_iter().map_while(|v| self.spend(1).map(|()| v))
    }
}

/// An offset, a count, or a size in a font. Its arithmetic never runs over, and never goes below 0: a number that is too
/// large stays so, and is then past the end of the data.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Num(u64);
impl Num {
    pub fn at(self) -> usize {
        self.0 as usize
    }
    pub fn checked_sub(self, less: impl Into<Num>) -> Option<Self> {
        self.0.checked_sub(less.into().0).map(Num)
    }
    pub fn u16(self) -> Option<u16> {
        self.0.try_into().ok()
    }
    pub fn min(self, other: impl Into<Num>) -> Self {
        Num(self.0.min(other.into().0))
    }
    pub fn max(self, other: impl Into<Num>) -> Self {
        Num(self.0.max(other.into().0))
    }
    /// How often `by` goes into it. By 0 it is 0.
    pub fn over(self, by: impl Into<Num>) -> Self {
        Num(self.0.checked_div(by.into().0).unwrap_or(0))
    }
}
impl From<f64> for Num {
    fn from(v: f64) -> Self {
        Num(v as u64)
    }
}
macro_rules! numbers {
    ($($t:ty)*) => {$(
        impl From<$t> for Num {
            #[allow(unused_comparisons)]
            fn from(v: $t) -> Self { Num(if v < 0 { 0 } else { v as u64 }) }
        }
        impl Add<Num> for $t { type Output = Num; fn add(self, b: Num) -> Num { Num::from(self) + b } }
        impl Mul<Num> for $t { type Output = Num; fn mul(self, b: Num) -> Num { Num::from(self) * b } }
        impl PartialEq<$t> for Num { fn eq(&self, b: &$t) -> bool { *self == Num::from(*b) } }
        impl PartialOrd<$t> for Num { fn partial_cmp(&self, b: &$t) -> Option<Ordering> { self.partial_cmp(&Num::from(*b)) } }
    )*};
}
numbers!(u8 u16 u32 usize i32);
impl<T: Into<Num>> Add<T> for Num {
    type Output = Num;
    fn add(self, b: T) -> Num { Num(self.0.saturating_add(b.into().0)) }
}
impl<T: Into<Num>> Mul<T> for Num {
    type Output = Num;
    fn mul(self, b: T) -> Num { Num(self.0.saturating_mul(b.into().0)) }
}
impl<T: Into<Num>> Sub<T> for Num {
    type Output = Num;
    fn sub(self, b: T) -> Num { Num(self.0.saturating_sub(b.into().0)) }
}

/// A part of a list, which is empty where its end is before its beginning, and ends where the list does.
pub(crate) fn span<T>(all: &mut [T], from: usize, to: usize) -> &mut [T] {
    let to = to.min(all.len());
    &mut all[from.min(to)..to]
}

/// The bytes of `part`, which is a part of `whole`, for as long as `whole` is there.
pub(crate) fn within<'a>(whole: &'a [u8], part: &[u8]) -> Option<&'a [u8]> {
    let from = (part.as_ptr() as usize).checked_sub(whole.as_ptr() as usize)?;
    whole.get(from..from.checked_add(part.len())?)
}

#[derive(Clone, Copy)]
pub(crate) struct Data<'a> {
    bytes: &'a [u8],
    budget: &'a Budget,
}

impl<'a> Data<'a> {
    pub fn new(bytes: &'a [u8], budget: &'a Budget) -> Self {
        Self { bytes, budget }
    }
    pub fn none(self) -> Self {
        Self { bytes: &[], ..self }
    }
    pub fn bytes(self) -> &'a [u8] {
        self.bytes
    }
    pub fn budget(self) -> &'a Budget {
        self.budget
    }
    pub fn len(self) -> usize {
        self.bytes.len()
    }
    pub fn is_empty(self) -> bool {
        self.bytes.is_empty()
    }
    #[inline]
    fn array<const N: usize>(self, at: Num) -> Option<[u8; N]> {
        self.budget.spend(1)?;
        self.bytes.get(at.at()..)?.first_chunk().copied()
    }
    pub fn u8(self, at: impl Into<Num>) -> Option<u8> {
        self.array(at.into()).map(|[v]| v)
    }
    pub fn i8(self, at: impl Into<Num>) -> Option<i8> {
        self.u8(at).map(|v| v as i8)
    }
    pub fn u16(self, at: impl Into<Num>) -> Option<u16> {
        self.array(at.into()).map(u16::from_be_bytes)
    }
    pub fn i16(self, at: impl Into<Num>) -> Option<i16> {
        self.array(at.into()).map(i16::from_be_bytes)
    }
    pub fn u24(self, at: impl Into<Num>) -> Option<u32> {
        self.array(at.into()).map(|[a, b, c]: [u8; 3]| u32::from_be_bytes([0, a, b, c]))
    }
    pub fn u32(self, at: impl Into<Num>) -> Option<u32> {
        self.array(at.into()).map(u32::from_be_bytes)
    }
    pub fn i32(self, at: impl Into<Num>) -> Option<i32> {
        self.array(at.into()).map(i32::from_be_bytes)
    }
    /// The same as numbers that are counted or measured with.
    pub fn n8(self, at: impl Into<Num>) -> Option<Num> {
        self.u8(at).map(Num::from)
    }
    pub fn n16(self, at: impl Into<Num>) -> Option<Num> {
        self.u16(at).map(Num::from)
    }
    pub fn n24(self, at: impl Into<Num>) -> Option<Num> {
        self.u24(at).map(Num::from)
    }
    pub fn n32(self, at: impl Into<Num>) -> Option<Num> {
        self.u32(at).map(Num::from)
    }
    pub fn tag(self, at: impl Into<Num>) -> Option<[u8; 4]> {
        self.array(at.into())
    }
    /// A number with 14 bits after the point.
    pub fn f2dot14(self, at: impl Into<Num>) -> Option<f32> {
        self.i16(at).map(|v| f32::from(v) / 16384.0)
    }
    /// A number with 16 bits after the point.
    pub fn fixed(self, at: impl Into<Num>) -> Option<f32> {
        self.i32(at).map(|v| v as f32 / 65536.0)
    }
    /// What begins at `at`.
    pub fn from(self, at: impl Into<Num>) -> Option<Self> {
        self.bytes.get(at.into().at()..).map(|bytes| Self { bytes, ..self })
    }
    pub fn part(self, at: impl Into<Num>, len: impl Into<Num>) -> Option<Self> {
        let at = at.into();
        self.range(at.at()..(at + len.into()).at())
    }
    pub fn range(self, range: Range<usize>) -> Option<Self> {
        self.bytes.get(range).map(|bytes| Self { bytes, ..self })
    }
    /// What the offset of 16 bits at `at` leads to. An offset of 0 leads nowhere.
    pub fn link16(self, at: impl Into<Num>) -> Option<Self> {
        self.n16(at).filter(|&v| v != 0).and_then(|v| self.from(v))
    }
    pub fn link32(self, at: impl Into<Num>) -> Option<Self> {
        self.n32(at).filter(|&v| v != 0).and_then(|v| self.from(v))
    }
}

/// Whether entry `k` of a set of ligatures is one that goes on with another glyph than `next`, so that it does not match. A font
/// may have a thousand for one letter, and nearly all are left here. The turn of the loop pays for it.
#[inline]
pub(crate) fn goes_on_otherwise(set: Data, k: Num, next: Option<u16>) -> bool {
    let read = |at: usize| set.bytes.get(at..)?.first_chunk().map(|b| u16::from_be_bytes(*b));
    let other = || {
        let at = usize::from(read((k * 2 + 2).at())?);
        Some(read(at + 2)? > 1 && (next.is_none() || read(at + 4)? != next?))
    };
    other().unwrap_or(false)
}

/// Find a key among `count` entries in order: the place of the entry for which `order` says `Equal`. `order` reads the font.
pub(crate) fn search(count: impl Into<Num>, mut order: impl FnMut(Num) -> Option<Ordering>) -> Option<Num> {
    let (mut low, mut high) = (0, count.into().0);
    while low < high { // halves
        let middle = low + (high - low) / 2;
        match order(Num(middle))? {
            Ordering::Equal => return Some(Num(middle)),
            Ordering::Less => low = middle + 1,
            Ordering::Greater => high = middle,
        }
    }
    None
}

/// The first among `count` numbers in order, which begin at `at`, that is not less than `least`.
pub(crate) fn first_from(d: Data, at: i32, count: Num, least: u16) -> Option<Num> {
    let all = d.from(at)?.bytes;
    let (mut low, mut high) = (0, count.at().min(all.len() / 2));
    d.budget.spend((usize::BITS - high.leading_zeros()) as usize)?;
    while low < high { // halves, paid above
        let middle = low + (high - low) / 2;
        if u16::from_be_bytes(*all.get(middle * 2..)?.first_chunk()?) < least { low = middle + 1 } else { high = middle }
    }
    Some(low.into())
}

/// Find a glyph among `count` entries in order, of `size` bytes each, which begin at `at`. Each has the first and the last
/// glyph that it is for, at the places `first` and `last` in it. Nothing is asked of a font as often as this is.
#[inline]
pub(crate) fn range_of(d: Data, at: i32, count: Num, size: impl Into<Num>, (first, last): (usize, usize), glyph: u16) -> Option<Num> {
    let (all, size) = (d.from(at)?.bytes, size.into().at());
    let (mut low, mut high) = (0, count.at().min(all.len().checked_div(size)?));
    d.budget.spend((usize::BITS - high.leading_zeros()) as usize + 1)?;
    while low < high { // halves, paid above
        let middle = low + (high - low) / 2;
        let entry = all.get(middle * size..)?;
        let read = |at: usize| entry.get(at..)?.first_chunk().map(|b| u16::from_be_bytes(*b));
        if read(last)? < glyph { low = middle + 1 } else if read(first)? > glyph { high = middle } else { return Some(middle.into()) }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_stop_and_ranges_are_never_turned_round() {
        assert_eq!((Num::from(1e300) + 2).at(), usize::MAX);
        assert_eq!(Num::from(u32::MAX) * u32::MAX * u32::MAX + 1, Num(u64::MAX));
        assert!(Num::from(3) - 4 == 0 && Num::from(-1) == 0 && Num::from(f64::NAN) == 0 && Num::from(5).over(0) == 0);
        let mut all = [1, 2, 3];
        assert_eq!((span(&mut all, 2, 1).len(), span(&mut all, 9, 12).len(), span(&mut all, 1, 9).len()), (0, 0, 2));
    }

    #[test]
    fn when_a_budget_is_spent_nothing_is_read() {
        let b = Budget::new(3);
        let d = Data::new(&[0, 7, 0, 9], &b);
        assert_eq!((d.u16(0), d.u16(2), d.u16(3), d.u16(0)), (Some(7), Some(9), None, None));
        let b = Budget::new(10);
        assert_eq!((b.count(u32::MAX).count(), b.left()), (10, 0));
        assert!(Budget::new(5).spend(6).is_none());
    }
}
