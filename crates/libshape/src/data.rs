//! Reading the big-endian numbers of a font. Every read says `None` past the end, so that a damaged offset ends what it is
//! for and nothing else.

#[derive(Clone, Copy, Default)]
pub(crate) struct Data<'a>(pub &'a [u8]);

impl<'a> Data<'a> {
    pub fn len(self) -> usize {
        self.0.len()
    }
    fn array<const N: usize>(self, at: usize) -> Option<[u8; N]> {
        self.0.get(at..at.checked_add(N)?)?.try_into().ok()
    }
    pub fn u8(self, at: usize) -> Option<u8> {
        self.0.get(at).copied()
    }
    pub fn i8(self, at: usize) -> Option<i8> {
        self.u8(at).map(|v| v as i8)
    }
    pub fn u16(self, at: usize) -> Option<u16> {
        self.array(at).map(u16::from_be_bytes)
    }
    pub fn i16(self, at: usize) -> Option<i16> {
        self.array(at).map(i16::from_be_bytes)
    }
    pub fn u24(self, at: usize) -> Option<u32> {
        self.array(at).map(|[a, b, c]: [u8; 3]| u32::from_be_bytes([0, a, b, c]))
    }
    pub fn u32(self, at: usize) -> Option<u32> {
        self.array(at).map(u32::from_be_bytes)
    }
    pub fn i32(self, at: usize) -> Option<i32> {
        self.array(at).map(i32::from_be_bytes)
    }
    pub fn tag(self, at: usize) -> Option<[u8; 4]> {
        self.array(at)
    }
    /// A number with 14 bits after the point.
    pub fn f2dot14(self, at: usize) -> Option<f32> {
        self.i16(at).map(|v| f32::from(v) / 16384.0)
    }
    /// A number with 16 bits after the point.
    pub fn fixed(self, at: usize) -> Option<f32> {
        self.i32(at).map(|v| v as f32 / 65536.0)
    }
    /// What begins at `at`.
    pub fn from(self, at: usize) -> Option<Self> {
        self.0.get(at..).map(Self)
    }
    pub fn part(self, at: usize, len: usize) -> Option<Self> {
        self.0.get(at..at.checked_add(len)?).map(Self)
    }
    /// What the offset of 16 bits at `at` leads to. An offset of 0 leads nowhere.
    pub fn link16(self, at: usize) -> Option<Self> {
        match self.u16(at)? {
            0 => None,
            v => self.from(v.into()),
        }
    }
    pub fn link32(self, at: usize) -> Option<Self> {
        match self.u32(at)? {
            0 => None,
            v => self.from(v as usize),
        }
    }
}

/// Find a key among `count` entries in order: the place of the entry for which `order` says `Equal`.
pub(crate) fn search(count: usize, mut order: impl FnMut(usize) -> Option<core::cmp::Ordering>) -> Option<usize> {
    let (mut low, mut high) = (0, count);
    while low < high {
        let middle = (low + high) / 2;
        match order(middle)? {
            core::cmp::Ordering::Equal => return Some(middle),
            core::cmp::Ordering::Less => low = middle + 1,
            core::cmp::Ordering::Greater => high = middle,
        }
    }
    None
}
