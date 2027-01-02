//! Which of a window's pictures may be shown: the last one that the program committed, and never one
//! that it is still drawing.
//!
//! A window has one target, and the program draws the next frame over the last. A frame that could not
//! be shown yet, because nobody sees the window or the screen had no room for it, waits there. When the
//! program begins another meanwhile, the waiting one is kept in a target of its own until it is shown or
//! a newer one is committed.

pub type Size = (u32, u32);

pub struct Frames {
    /// Where the program draws.
    pub target: u64,
    pub size: Size,
    /// The target holds something that is not committed.
    drawing: bool,
    /// The last committed frame is not on the screen.
    waiting: bool,
    /// That frame, where the program draws over it.
    kept: Option<(u64, Size)>,
}

impl Frames {
    pub fn new(target: u64, size: Size) -> Self {
        Self { target, size, drawing: false, waiting: false, kept: None }
    }

    /// The program draws from here on. True when the target holds a frame that waits: `keep` takes a
    /// copy of it, and without one that frame is never shown.
    pub fn begin(&mut self) -> bool {
        !core::mem::replace(&mut self.drawing, true) && self.waiting
    }
    pub fn keep(&mut self, copy: u64) {
        self.kept = Some((copy, self.size));
    }

    /// The program draws into another target. What is given back is of no use any more, here as below.
    #[must_use]
    pub fn replace(&mut self, target: u64, size: Size) -> Option<u64> {
        let waits = self.begin();
        let old = (core::mem::replace(&mut self.target, target), core::mem::replace(&mut self.size, size));
        if waits {
            self.kept = Some(old);
        }
        (!waits).then_some(old.0)
    }

    /// The target holds a whole frame now.
    #[must_use]
    pub fn commit(&mut self) -> Option<u64> {
        (self.drawing, self.waiting) = (false, true);
        self.kept.take().map(|(copy, _)| copy)
    }

    /// The frame that is to be shown, if one is.
    pub fn waiting(&self) -> Option<(u64, Size)> {
        let newest = if self.drawing { self.kept } else { Some((self.target, self.size)) };
        newest.filter(|_| self.waiting)
    }

    /// That frame is on the screen, or cannot come there any more.
    #[must_use]
    pub fn settled(&mut self) -> Option<u64> {
        self.waiting = false;
        self.kept.take().map(|(copy, _)| copy)
    }

    pub fn all(self) -> impl Iterator<Item = u64> {
        core::iter::once(self.target).chain(self.kept.map(|(copy, _)| copy))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIZE: Size = (600, 300);

    #[test]
    fn a_frame_that_is_being_drawn_is_never_shown() {
        let mut frames = Frames::new(1, SIZE);
        assert_eq!(frames.waiting(), None);
        assert!(!frames.begin());
        assert_eq!(frames.waiting(), None, "the first frame is not committed");
        assert_eq!(frames.commit(), None);
        assert_eq!(frames.waiting(), Some((1, SIZE)));
        // It could not be shown, and the next one is begun over it.
        assert!(frames.begin());
        frames.keep(2);
        assert!(!frames.begin(), "it is kept once");
        assert_eq!(frames.waiting(), Some((2, SIZE)));
        assert_eq!(frames.settled(), Some(2));
        assert_eq!(frames.waiting(), None, "what is drawn now waits for its own commit");
        assert_eq!(frames.commit(), None);
        assert_eq!(frames.waiting(), Some((1, SIZE)));
    }

    #[test]
    fn a_newer_frame_takes_the_place_of_one_that_waits() {
        let mut frames = Frames::new(1, SIZE);
        let _ = frames.commit();
        assert!(frames.begin());
        frames.keep(2);
        assert_eq!(frames.commit(), Some(2));
        assert_eq!(frames.waiting(), Some((1, SIZE)));
        // No copy could be made: then nothing is shown before the next commit.
        assert!(frames.begin());
        assert_eq!(frames.waiting(), None);
        assert_eq!(frames.commit(), None);
        assert_eq!(frames.settled(), None);
    }

    #[test]
    fn a_frame_that_waits_outlives_a_change_of_size() {
        let mut frames = Frames::new(1, SIZE);
        let _ = frames.commit();
        assert_eq!(frames.replace(2, (700, 400)), None);
        assert_eq!(frames.waiting(), Some((1, SIZE)), "the larger target holds only a part");
        assert_eq!(frames.replace(3, (800, 400)), Some(2));
        assert_eq!(frames.waiting(), Some((1, SIZE)));
        assert!(!frames.begin());
        assert_eq!(frames.commit(), Some(1));
        assert_eq!(frames.settled(), None);
        assert_eq!(frames.replace(4, SIZE), Some(3), "a frame that was shown is not kept");
        assert_eq!(frames.waiting(), None);
        let _ = frames.commit();
        assert!(frames.begin());
        frames.keep(5);
        assert_eq!(frames.all().collect::<Vec<_>>(), [4, 5]);
    }
}
