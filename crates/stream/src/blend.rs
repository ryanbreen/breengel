//! Which blended draws share a copy of the target.
//!
//! A device that cannot read the target that it draws into blends with a copy of it, and for that copy it ends its
//! pass. The draws after it that blend only with what was there before need no copy of their own, so a line of text
//! takes one pass, and not one for each character. A [`Group`] says which ones those are. The validator counts a
//! stream with it, and a translator makes its copies by it, so a stream pays for what the device does.

use super::limits;

/// The boxes that the copies of a group are made of.
pub const COPIES: usize = 4;
/// The boxes that a group draws.
pub const BOXES: usize = 64;

const _: () = assert!(limits::SIDE <= TOP as u32);
const TOP: u64 = 0x7fff;
/// The lowest and the highest bit of each of a word's four parts.
const LOW: u64 = 0x0001_0001_0001_0001;
const HIGH: u64 = LOW << 15;

/// The draws of a stream from one copy to the next. Boxes are `[x0, y0, x1, y1]` in a target whose sides are at most
/// [`limits::SIDE`], and none is empty.
pub struct Group {
    open: bool,
    copies: [[u32; 4]; COPIES],
    copied: usize,
    drawn: [u64; BOXES],
    len: usize,
    /// The pixels between boxes that the copies of the stream may still take.
    between: u64,
}

impl Default for Group {
    fn default() -> Self {
        Self::new()
    }
}

impl Group {
    /// None yet. One of them serves a whole stream.
    pub const fn new() -> Self {
        Group { open: false, copies: [[0; 4]; COPIES], copied: 0, drawn: [0; BOXES], len: 0, between: limits::COPIES_BETWEEN }
    }

    /// Begin a group with a blended draw into `r`, for which a copy is made. Returns the pixels of the copy.
    pub fn begin(&mut self, r: [u32; 4]) -> u64 {
        (self.open, self.copied, self.len) = (true, 1, 1);
        self.copies[0] = r;
        self.drawn[0] = packed(r);
        area(r)
    }

    /// Whether a draw can still be one of it.
    pub fn is_open(&self) -> bool {
        self.open
    }

    /// End it: what comes next is not a draw into the target.
    pub fn end(&mut self) {
        self.open = false;
    }

    /// A draw into `r` that reads nothing of the target. Returns whether the group goes on after it.
    #[inline(always)]
    pub fn plain(&mut self, r: [u32; 4]) -> bool {
        if self.open {
            self.draw(r);
        }
        self.open
    }

    /// A blended draw into `r`. Returns the pixels that the group's copies take for it, or `None` where it needs what
    /// the group has drawn, or has no room in it: the group has ended, and another one begins with this draw.
    pub fn blended(&mut self, r: [u32; 4]) -> Option<u64> {
        self.open &= self.len < BOXES && !self.meets(r);
        if !self.open {
            return None;
        }
        let more = self.copy(r);
        self.open = more.is_some();
        if self.open {
            self.draw(r);
        }
        more
    }

    /// The boxes to copy before the group is drawn.
    pub fn copies(&self) -> &[[u32; 4]] {
        &self.copies[..self.copied]
    }

    fn draw(&mut self, r: [u32; 4]) {
        self.open = self.len < BOXES;
        if self.open {
            self.drawn[self.len] = packed(r);
            self.len += 1;
        }
    }

    /// Whether `r` has a pixel of a box that the group has drawn. Two boxes meet where each one's low corner is
    /// below the other's high one: four comparisons, which one subtraction makes.
    fn meets(&self, [x0, y0, x1, y1]: [u32; 4]) -> bool {
        let high = (packed([x1, y1, x0, y0]) | HIGH) - LOW;
        // Every one of them: mostly none meets, and a loop without a way out is the faster one.
        self.drawn[..self.len].iter().fold(false, |met, low| met | ((high - low) & HIGH == HIGH))
    }

    /// Add `r` to a copy that it lies near, with what is between them, or as its own: some pixels more cost less than
    /// another copy.
    fn copy(&mut self, r: [u32; 4]) -> Option<u64> {
        for old in &mut self.copies[..self.copied] {
            let both = [old[0].min(r[0]), old[1].min(r[1]), old[2].max(r[2]), old[3].max(r[3])];
            let more = area(both).saturating_sub(area(*old) + area(r));
            if more <= limits::COPY_BETWEEN.min(self.between) {
                self.between -= more;
                *old = both;
                return Some(area(r) + more);
            }
        }
        *self.copies.get_mut(self.copied)? = r;
        self.copied += 1;
        Some(area(r))
    }
}

/// A box's low corner, and its high one counted from the top, so that a part of it is less the more it reaches.
fn packed([x0, y0, x1, y1]: [u32; 4]) -> u64 {
    u64::from(x0) | u64::from(y0) << 16 | (TOP - u64::from(x1)) << 32 | (TOP - u64::from(y1)) << 48
}

fn area([x0, y0, x1, y1]: [u32; 4]) -> u64 {
    u64::from(x1 - x0) * u64::from(y1 - y0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::draw::overlap;

    #[test]
    fn a_group_meets_what_it_has_drawn_and_nothing_else() {
        let mut seed = 7u64;
        let mut next = |below: u64| {
            seed = seed.wrapping_mul(0x5851_f42d_4c95_7f2d).wrapping_add(0x1405_7b7e_f767_814f);
            ((seed >> 33) % below) as u32
        };
        for round in 0..20_000 {
            let side = [4, 64, limits::SIDE][round % 3];
            let mut one = || {
                let (x, y) = (next(side as u64), next(side as u64));
                [x, y, x + 1 + next((side - x) as u64), y + 1 + next((side - y) as u64)]
            };
            let (first, second, third) = (one(), one(), one());
            let mut group = Group::new();
            group.begin(first);
            assert!(group.plain(second));
            assert_eq!(group.meets(third), overlap(first, third) || overlap(second, third), "{first:?} {second:?} {third:?}");
        }
    }

    #[test]
    fn a_group_ends_where_it_is_full_and_where_a_copy_has_no_place() {
        let dot = |n: u32| [2 * n, 0, 2 * n + 1, 1];
        let mut group = Group::new();
        assert_eq!((group.blended(dot(0)), group.plain(dot(0))), (None, false));
        assert_eq!(group.begin(dot(0)), 1);
        for n in 1..BOXES as u32 {
            assert_eq!(group.blended(dot(n)), Some(2), "the dot and the one before it");
        }
        assert_eq!(group.copies(), [[0, 0, 2 * BOXES as u32 - 1, 1]]);
        assert_eq!(group.blended(dot(BOXES as u32)), None);
        assert!(!group.plain(dot(90)), "it has ended");
        // Boxes far apart, each with a copy of its own.
        let far = |n: u32| [4000 * n, 4000 * n, 4000 * n + 10, 4000 * n + 10];
        group.begin(far(0));
        for n in 1..COPIES as u32 {
            assert_eq!(group.blended(far(n)), Some(100));
        }
        assert_eq!(group.copies().len(), COPIES);
        assert_eq!(group.blended([100, 0, 101, 1]), Some(1 + 101 * 10 - 101), "it is near the first");
        assert_eq!(group.blended([0, 16_000, 1, 16_001]), None);
    }
}
