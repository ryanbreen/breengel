//! What a draw takes, in steps of work (docs/stream.md) or in pixels. Sums and products end at the largest number there
//! is instead of running over it, so that whatever a page or a font asks for has a price, and too much has the highest.

use core::ops::{Add, AddAssign, Mul};

use crate::surface::Box64;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Price(pub u64);

impl Price {
    pub const NONE: Self = Self(0);
    pub const MOST: Self = Self(u64::MAX);

    /// Of so many rows of so many.
    pub const fn sides(w: u64, h: u64) -> Self {
        Self(w.saturating_mul(h))
    }
    /// The pixels of a box: none of one that is empty, and at least one of any other.
    pub fn pixels(b: &Box64) -> Self {
        if b.is_empty() { Self::NONE } else { Self::sides(b.x0.abs_diff(b.x1), b.y0.abs_diff(b.y1)) }
    }
}
impl Add for Price {
    type Output = Self;
    fn add(self, o: Self) -> Self { Self(self.0.saturating_add(o.0)) }
}
impl AddAssign for Price {
    fn add_assign(&mut self, o: Self) { *self = *self + o; }
}
impl Mul<u64> for Price {
    type Output = Self;
    fn mul(self, by: u64) -> Self { Self(self.0.saturating_mul(by)) }
}
impl core::iter::Sum for Price {
    fn sum<I: Iterator<Item = Self>>(all: I) -> Self { all.fold(Self::NONE, Self::add) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_price_ends_at_the_most_and_is_never_nothing() {
        let (low, high) = (i64::MIN, i64::MAX);
        let mut all = alloc::vec![low, low + 1, -2_000_000_000, -1, 0, 1, 2_000_000_000, high - 1, high];
        // Numbers of every size between them.
        for shift in 0..62 { all.extend([0x5A5A_5A5A_5A5A_5A5A >> shift, -(0x5A5A_5A5A_5A5A_5A5A >> shift)]); }
        for &x0 in &all {
            for &x1 in &all {
                let b = Box64 { x0, y0: x0 / 3, x1, y1: x1 / 2 };
                let pixels = Price::pixels(&b);
                assert_eq!(pixels == Price::NONE, b.is_empty(), "{b:?}");
                let right = (i128::from(x1) - i128::from(x0)) * (i128::from(b.y1) - i128::from(b.y0));
                if !b.is_empty() { assert_eq!(pixels.0, u64::try_from(right).unwrap_or(u64::MAX)); }
                for by in [1, 70, u64::MAX] {
                    assert_eq!((pixels * by).0, pixels.0.checked_mul(by).unwrap_or(u64::MAX));
                    assert!(pixels * by + pixels >= pixels);
                }
            }
        }
        assert_eq!([Price::MOST, Price(1), Price::MOST].into_iter().sum::<Price>(), Price::MOST);
    }
}
