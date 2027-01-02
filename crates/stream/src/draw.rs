//! The command that draws with a pipeline of the catalog and its parameters.
use super::{
    pipeline as p,
    stream::{self, SourceInfo},
};

pub const COMMAND: u32 = 9;
pub const HEADER: usize = 10;
pub const INSTANCE: usize = 20;
pub const OVERLAP: u32 = 20;
pub const PARAMETERS: u32 = 21;
/// Sampled color flags: source X is opaque, and destination X must be opaque.
/// OVER/OVER_STRAIGHT use both; COPY_SCALED uses SOURCE_OPAQUE to force output X.
pub const SOURCE_OPAQUE: u32 = 1;
pub const DESTINATION_OPAQUE: u32 = 2;
// Parameterized COPY uses [texel x minus pixel x, texel y minus pixel y, force opaque].

#[derive(Clone, Copy, Debug)]
pub struct Instance {
    pub rect: [i32; 4],
    pub params: [u32; 16],
}

pub const fn blended(pipe: u32) -> bool {
    matches!(
        pipe,
        p::OVER | p::OVER_STRAIGHT | p::COVERAGE | p::COVERAGE_SPANS | p::BITMAP_TEXT | p::COVERAGE_OVER | p::SOLID_OVER
    )
}
pub const fn sampled(pipe: u32) -> bool {
    matches!(
        pipe,
        p::COPY | p::COPY_SCALED
            | p::NEAREST_SCALED
            | p::BOX_FILTER
            | p::OVER
            | p::OVER_STRAIGHT
            | p::COVERAGE
            | p::BITMAP_TEXT
            | p::COVERAGE_OVER
    )
}
/// The steps of work of one pixel, where a pixel of `SOLID` is one: what each was measured to take, rounded up to
/// a power of two (`crates/system/tests/costs.rs`). For `BOX_FILTER` it is a texel's, and a pixel counts as 32 of
/// them more. For `COVERAGE_SPANS` it is a crossing's, and a pixel counts as one more.
pub const fn steps(pipe: u32) -> Option<u64> {
    match pipe {
        p::COPY => Some(1),
        p::OVER | p::OVER_STRAIGHT | p::COVERAGE | p::BITMAP_TEXT | p::COVERAGE_OVER | p::SOLID_OVER => Some(2),
        p::LINE | p::CIRCLE_FILL | p::CIRCLE_OUTLINE => Some(2),
        p::COPY_SCALED | p::NEAREST_SCALED | p::GRADIENT_V | p::ROUNDED_RECT | p::TRIANGLE => Some(4),
        p::BOX_FILTER => Some(TEXEL),
        p::COVERAGE_SPANS => Some(64),
        _ => None,
    }
}
/// The work of one texel that `BOX_FILTER` reads.
const TEXEL: u64 = 4;
/// The work of one pixel of `BOX_FILTER`, which is the mean of a part of the texture. It takes the sides of the
/// texture's rectangle and then those of the picture that is made of it, none of which is 0.
pub const fn box_steps([from_w, from_h, w, h]: [u32; 4]) -> u64 {
    (from_w.div_ceil(w) as u64 * from_h.div_ceil(h) as u64).saturating_add(32).saturating_mul(TEXEL)
}
pub fn overlap(a: [u32; 4], b: [u32; 4]) -> bool {
    a[0] < b[2] && b[0] < a[2] && a[1] < b[3] && b[1] < a[3]
}
/// The parameters of an instance for a target that begins at `origin` in the places that they have: the places of its
/// shape, or of the pixels whose texels they say, move with it.
pub fn moved(pipe: u32, mut a: [u32; 16], [x, y]: [i32; 2]) -> [u32; 16] {
    let places = match pipe {
        // From a pixel to its texel.
        p::COPY => {
            (a[0], a[1]) = ((a[0] as i32).saturating_add(x) as u32, (a[1] as i32).saturating_add(y) as u32);
            0
        }
        p::SOLID | p::SOLID_OVER => 0,
        p::GRADIENT_V => {
            a[0] = (a[0] as i32).saturating_sub(y) as u32;
            0
        }
        p::LINE => 2,
        p::TRIANGLE => 3,
        _ => 1,
    };
    for at in a[..2 * places].chunks_exact_mut(2) {
        (at[0], at[1]) = ((at[0] as i32).saturating_sub(x) as u32, (at[1] as i32).saturating_sub(y) as u32);
    }
    a
}
/// Refuse unused operands and domains before device work. Signed sizes are permitted
/// for shapes: nonpositive sizes have the contract's empty-set meaning.
pub fn valid(pipe: u32, a: &[u32; 16], tex: Option<SourceInfo>) -> bool {
    let used = match pipe {
        p::COPY => 3,
        p::COPY_SCALED => 5,
        p::NEAREST_SCALED | p::BOX_FILTER => 8,
        p::OVER | p::OVER_STRAIGHT | p::COVERAGE_OVER => 4,
        p::SOLID_OVER => 0,
        p::COVERAGE => 5,
        p::COVERAGE_SPANS => 5,
        p::BITMAP_TEXT => 8,
        p::LINE => 4,
        p::CIRCLE_FILL | p::CIRCLE_OUTLINE => 3,
        p::ROUNDED_RECT => 5,
        p::GRADIENT_V => 3,
        p::TRIANGLE => 6,
        _ => return false,
    };
    if a[used..].iter().any(|&x| x != 0) {
        return false;
    }
    match pipe {
        p::COPY => a[2] <= 1,
        p::COPY_SCALED => a[4] > 0 && a[4] <= i32::MAX as u32,
        p::NEAREST_SCALED | p::BOX_FILTER => {
            a[2] > 0
                && a[3] > 0
                && a[2] <= 16384
                && a[3] <= 16384
                && a[6] > 0
                && a[7] > 0
                && (pipe != p::BOX_FILTER || (a[6] >= a[2] && a[7] >= a[3]))
        }
        p::COVERAGE => {
            a[4] <= 1 && tex.is_some_and(|t| (a[4] == 0) == (t.format == super::format::R8))
        }
        p::BITMAP_TEXT => {
            a[4] > 0
                && a[4] <= 16384
                && a[5] > 0
                && a[5] <= 16384
                && a[6] > 0
                && a[6] <= i32::MAX as u32
                && a[7] <= 1
                && (a[7] != 0 || a[4] <= 8)
                && tex.is_some_and(|t| t.format == super::format::R8)
        }
        p::COVERAGE_SPANS => {
            a[2] > 0 && a[2] <= 16384 && a[3] > 0 && a[3] <= 16384 && a[4] % 4 == 0
        }
        _ => true,
    }
}
/// Whether every texel that the instance names is in its texture. What is not drawn because of the target or
/// the scissor counts too: whether a stream is good does not depend on where its target ends. A rectangle
/// without pixels names none, except where the parameters alone give the source rectangle.
pub fn inside(pipe: u32, rect: [i32; 4], a: &[u32; 16], tex: SourceInfo) -> bool {
    let s = a.map(|v| i64::from(v as i32));
    let [x0, y0, x1, y1] = rect.map(i64::from);
    let (width, height) = (i64::from(tex.width), i64::from(tex.height));
    let within = |x: i64, y: i64, w: i64, h: i64| x >= 0 && y >= 0 && x + w <= width && y + h <= height;
    if matches!(pipe, p::NEAREST_SCALED | p::BOX_FILTER) {
        // A size has no sign.
        return within(s[4], s[5], i64::from(a[6]), i64::from(a[7]));
    }
    if pipe == p::BITMAP_TEXT {
        // A row of bits is one texel.
        return within(s[2], s[3], if a[7] != 0 { s[4] } else { 1 }, s[5]);
    }
    if x1 <= x0 || y1 <= y0 {
        return true;
    }
    match pipe {
        p::COPY => within(x0 + s[0], y0 + s[1], x1 - x0, y1 - y0),
        p::COPY_SCALED => {
            let texel = |at: i64, origin: i64, first: i64| (at - origin).div_euclid(s[4]) + first;
            let (left, top) = (texel(x0, s[0], s[2]), texel(y0, s[1], s[3]));
            within(left, top, texel(x1 - 1, s[0], s[2]) + 1 - left, texel(y1 - 1, s[1], s[3]) + 1 - top)
        }
        p::OVER | p::OVER_STRAIGHT | p::COVERAGE | p::COVERAGE_OVER => within(x0 - s[0] + s[2], y0 - s[1] + s[3], x1 - x0, y1 - y0),
        _ => true,
    }
}
/// The part of an instance's rectangle that is in the target, the scissor, and the box of its shape or of its
/// scaled picture, glyph, or row of bits. The device decides about the pixels inside a shape.
pub fn clip(
    pipe: u32,
    i: Instance,
    width: u32,
    height: u32,
    scissor: Option<[i32; 4]>,
) -> Option<[u32; 4]> {
    let a = i.params.map(|v| v as i32 as i64);
    let bound = match pipe {
        p::LINE => Some([
            a[0].min(a[2]),
            a[1].min(a[3]),
            a[0].max(a[2]) + 1,
            a[1].max(a[3]) + 1,
        ]),
        p::CIRCLE_FILL | p::CIRCLE_OUTLINE => {
            if a[2] < 0 {
                return None;
            }
            Some([a[0] - a[2], a[1] - a[2], a[0] + a[2] + 1, a[1] + a[2] + 1])
        }
        p::ROUNDED_RECT => {
            if a[2] <= 0 || a[3] <= 0 {
                return None;
            }
            Some([a[0], a[1], a[0] + a[2], a[1] + a[3]])
        }
        p::GRADIENT_V => {
            if a[1] <= 0 {
                return None;
            }
            Some([0, a[0], width as i64, a[0] + a[1]])
        }
        p::TRIANGLE => Some([
            a[0].min(a[2]).min(a[4]),
            a[1].min(a[3]).min(a[5]),
            a[0].max(a[2]).max(a[4]) + 1,
            a[1].max(a[3]).max(a[5]) + 1,
        ]),
        p::NEAREST_SCALED | p::BOX_FILTER | p::COVERAGE_SPANS => Some([a[0], a[1], a[0] + a[2], a[1] + a[3]]),
        p::BITMAP_TEXT => Some([a[0], a[1], a[0] + a[4] * a[6], a[1] + a[5] * a[6]]),
        _ => None,
    };
    let mut r = i.rect.map(i64::from);
    if let Some(b) = bound {
        r = [
            r[0].max(b[0]),
            r[1].max(b[1]),
            r[2].min(b[2]),
            r[3].min(b[3]),
        ];
    }
    if r[2] <= r[0] || r[3] <= r[1] {
        return None;
    }
    stream::clipped(
        r.map(|v| v.clamp(i32::MIN as i64, i32::MAX as i64) as i32),
        width,
        height,
        scissor,
    )
}

pub fn encode(
    out: &mut impl Extend<u32>,
    pipe: u32,
    color: u32,
    texture: u64,
    buffer: u64,
    data_bytes: u32,
    instances: &[Instance],
) {
    out.extend([
        COMMAND,
        (HEADER + INSTANCE * instances.len()) as u32,
        pipe,
        color,
        texture as u32,
        (texture >> 32) as u32,
        buffer as u32,
        (buffer >> 32) as u32,
        data_bytes,
        instances.len() as u32,
    ]);
    for i in instances {
        out.extend(i.rect.map(|x| x as u32));
        out.extend(i.params);
    }
}

/// As many boxes are compared each with each.
#[cfg(feature = "alloc")]
const FEW: usize = 16;

/// The clipped boxes of one blended draw: a few in place, and more in memory.
#[cfg(feature = "alloc")]
#[derive(Default)]
pub(crate) struct Apart {
    few: [[u32; 4]; FEW],
    len: usize,
    many: alloc::vec::Vec<[u32; 4]>,
}
#[cfg(feature = "alloc")]
impl Apart {
    pub(crate) fn clear(&mut self) {
        self.len = 0;
        self.many.clear();
    }
    pub(crate) fn push(&mut self, r: [u32; 4]) -> Result<(), alloc::collections::TryReserveError> {
        if let Some(place) = self.few.get_mut(self.len) {
            *place = r;
        } else {
            if self.many.is_empty() {
                self.many.try_reserve(2 * FEW)?;
                self.many.extend_from_slice(&self.few);
            }
            self.many.try_reserve(1)?;
            self.many.push(r);
        }
        self.len += 1;
        Ok(())
    }
    pub(crate) fn boxes(&self) -> &[[u32; 4]] {
        self.few.get(..self.len).unwrap_or(&self.many)
    }
}

/// Whether no two of the rectangles, none of which is empty, have a pixel in common. More than a few are swept by
/// their x, with how many of them cover each stretch between two of their edges in y. So the work follows the number of
/// rectangles, however tall they are. An end sorts before a start at the same x, because that column is not its own.
#[cfg(feature = "alloc")]
pub fn disjoint(rectangles: &[[u32; 4]]) -> Result<bool, alloc::collections::TryReserveError> {
    use alloc::vec::Vec;
    if rectangles.len() <= FEW {
        return Ok(!rectangles.iter().enumerate().any(|(n, &a)| rectangles[..n].iter().any(|&b| overlap(a, b))));
    }
    let mut events = Vec::new();
    events.try_reserve_exact(rectangles.len() * 2)?;
    for r in rectangles {
        events.push((r[0], 1i32, r[1], r[3]));
        events.push((r[2], -1i32, r[1], r[3]));
    }
    events.sort_unstable();
    let bottom = rectangles.iter().map(|r| r[1]).min().unwrap();
    let top = rectangles.iter().map(|r| r[3]).max().unwrap();
    // Where there are fewer edges than rows, the stretches between them. Else the rows do.
    let mut edges = Vec::new();
    if rectangles.len() * 2 < (top - bottom) as usize {
        edges.try_reserve_exact(rectangles.len() * 2)?;
        edges.extend(rectangles.iter().flat_map(|r| [r[1], r[3]]));
        edges.sort_unstable();
        edges.dedup();
    }
    let place = |y: u32| if edges.is_empty() { y - bottom } else { edges.partition_point(|&edge| edge < y) as u32 };
    let side = place(top).next_power_of_two();
    let mut maximum = Vec::new();
    let mut lazy = Vec::new();
    maximum.try_reserve_exact(4 * side as usize)?;
    lazy.try_reserve_exact(4 * side as usize)?;
    maximum.resize(4 * side as usize, 0i32);
    lazy.resize(4 * side as usize, 0i32);
    fn update(
        maximum: &mut [i32],
        lazy: &mut [i32],
        node: usize,
        lo: u32,
        hi: u32,
        a: u32,
        b: u32,
        delta: i32,
    ) {
        if b <= lo || hi <= a {
            return;
        }
        if a <= lo && hi <= b {
            maximum[node] += delta;
            lazy[node] += delta;
            return;
        }
        let mid = (lo + hi) / 2;
        update(maximum, lazy, node * 2, lo, mid, a, b, delta);
        update(maximum, lazy, node * 2 + 1, mid, hi, a, b, delta);
        maximum[node] = lazy[node] + maximum[node * 2].max(maximum[node * 2 + 1]);
    }
    for (_, delta, y0, y1) in events {
        update(&mut maximum, &mut lazy, 1, 0, side, place(y0), place(y1), delta);
        if maximum[1] > 1 {
            return Ok(false);
        }
    }
    Ok(true)
}

#[cfg(all(test, feature = "alloc"))]
mod tests {
    use super::*;
    use super::super::stream::{self, encode, Resolver, SourceInfo, TargetInfo};
    use alloc::vec::Vec;
    struct Resources;
    impl Resolver for Resources {
        fn target(&self, h: u64) -> Option<TargetInfo> {
            (h == 1).then_some(TargetInfo {
                width: 64,
                height: 32,
                format: 0,
                invalid: false,
            })
        }
        fn source(&self, h: u64) -> Option<SourceInfo> {
            (h == 2).then_some(SourceInfo {
                width: 64,
                height: 32,
                format: 0,
                invalid: false,
            })
        }
        fn buffer_size(&self, _h: u64) -> Option<u64> {
            None
        }
        fn buffer_rect(&self, _h: u64, _o: u64) -> [i32; 4] {
            panic!("no buffers in these streams")
        }
    }
    fn instance(rect: [i32; 4]) -> Instance {
        Instance {
            rect,
            params: [0; 16],
        }
    }
    #[test]
    fn hazard_refuses_overlap_at_the_command_and_counts_the_copy() {
        let mut s = Vec::new();
        encode::begin(&mut s, 1);
        super::encode(
            &mut s,
            p::OVER,
            0,
            2,
            0,
            0,
            &[instance([0, 0, 8, 8]), instance([8, 0, 16, 8])],
        );
        let plan = stream::validate(&s[..], &Resources).unwrap();
        assert_eq!(
            (plan.area, plan.estimate, plan.scratch),
            (128, 2 * 128 + 128, [[16, 8], [0, 0]])
        );
        s[HEADER + 4 + INSTANCE] = 7;
        assert_eq!(
            stream::validate(&s[..], &Resources),
            Err(stream::Refusal {
                index: 1,
                error: OVERLAP
            })
        );
    }
    #[test]
    fn sweep_checks_both_axes_and_half_open_edges() {
        assert!(disjoint(&[[0, 0, 5, 5], [0, 5, 5, 10], [5, 0, 10, 10]]).unwrap());
        assert!(!disjoint(&[[0, 0, 5, 5], [4, 4, 8, 8]]).unwrap());
        let rs: Vec<_> = (0..16384).map(|x| [x, 0, x + 1, 16384]).collect();
        assert!(disjoint(&rs).unwrap());
    }
    #[test]
    fn a_sweep_finds_what_comparing_each_with_each_finds() {
        let mut seed = 3u64;
        let mut next = |below: u32| {
            seed = seed.wrapping_mul(0x5851_f42d_4c95_7f2d).wrapping_add(0x1405_7b7e_f767_814f);
            (seed >> 33) as u32 % below
        };
        let mut found = [0; 2];
        for round in 0..3000 {
            // Places on a grid, so that none overlap, and for half of the rounds one box of any size besides.
            let (count, cell) = (2 + next(60), [3, 40, 250][round % 3]);
            let mut places: Vec<u32> = (0..64).collect();
            for n in (1..64).rev() { places.swap(n, next(n as u32 + 1) as usize); }
            let mut boxes: Vec<[u32; 4]> = places[..count as usize].iter().map(|n| {
                let (x, y) = (n % 8 * cell, n / 8 * cell);
                [x, y, x + 1 + next(cell), y + 1 + next(cell)]
            }).collect();
            if round % 2 == 0 {
                let (x, y) = (next(8 * cell), next(8 * cell));
                boxes.push([x, y, x + 1 + next(cell), y + 1 + next(cell)]);
            }
            let expected = !(0..boxes.len()).any(|a| (0..a).any(|b| overlap(boxes[a], boxes[b])));
            assert_eq!(disjoint(&boxes).unwrap(), expected, "{boxes:?}");
            found[usize::from(expected)] += 1;
            let mut apart = Apart::default();
            for _ in 0..2 {
                apart.clear();
                boxes.iter().for_each(|&r| apart.push(r).unwrap());
                assert_eq!(apart.boxes(), boxes);
            }
        }
        assert!(found[0] > 500 && found[1] > 500, "{found:?}");
    }
    #[test]
    fn a_copy_s_third_parameter_is_a_flag_and_the_rest_are_0() {
        let tex = Some(stream::SourceInfo { width: 5, height: 4, format: 0, invalid: false });
        let mut params = [0; 16];
        params[..3].copy_from_slice(&[(-2i32) as u32, (-1i32) as u32, 1]);
        assert!(valid(p::COPY, &params, tex));
        params[2] = 2;
        assert!(!valid(p::COPY, &params, tex));
        params[2] = 0;
        params[3] = 1;
        assert!(!valid(p::COPY, &params, tex));
    }
    #[test]
    fn parameters_and_unused_handles_are_atomic_refusals() {
        for (pipe, params, texture, buffer, bytes) in [
            (p::COPY_SCALED, [0; 16], 2, 0, 0),
            (p::LINE, [1; 16], 0, 0, 0),
            (p::LINE, [0; 16], 2, 0, 0),
            (p::LINE, [0; 16], 0, 2, 4),
        ] {
            let mut s = Vec::new();
            encode::begin(&mut s, 1);
            super::encode(
                &mut s,
                pipe,
                0,
                texture,
                buffer,
                bytes,
                &[Instance {
                    rect: [0, 0, 8, 8],
                    params,
                }],
            );
            assert_eq!(
                stream::validate(&s[..], &Resources),
                Err(stream::Refusal {
                    index: 1,
                    error: PARAMETERS
                })
            );
        }
    }
    #[test]
    fn extreme_bounds_use_wide_geometry() {
        let mut a = [0; 16];
        a[..3].copy_from_slice(&[i32::MAX as u32, 0, i32::MAX as u32]);
        assert_eq!(
            clip(
                p::CIRCLE_FILL,
                Instance {
                    rect: [0, 0, 64, 32],
                    params: a
                },
                64,
                32,
                None
            ),
            Some([0, 0, 64, 32])
        );
        a[2] = u32::MAX;
        assert!(clip(
            p::CIRCLE_FILL,
            Instance {
                rect: [0, 0, 64, 32],
                params: a
            },
            64,
            32,
            None
        )
        .is_none());
    }
    #[test]
    fn crossing_sort_treats_both_signed_zeros_as_equal() {
        struct Buffer(Vec<u32>);
        impl Resolver for Buffer {
            fn target(&self, h: u64) -> Option<TargetInfo> {
                Resources.target(h)
            }
            fn source(&self, h: u64) -> Option<SourceInfo> {
                Resources.source(h)
            }
            fn buffer_size(&self, h: u64) -> Option<u64> {
                (h == 3).then_some(self.0.len() as u64 * 4)
            }
            fn buffer_rect(&self, _h: u64, _o: u64) -> [i32; 4] {
                panic!("word-addressed crossing data")
            }
            fn buffer_word(&self, _h: u64, o: u64) -> u32 {
                self.0[o as usize / 4]
            }
        }
        let r = Buffer(alloc::vec![
            0,
            2,
            2,
            2,
            2,
            2,
            2,
            2,
            2,
            0,
            1,
            0x80000000,
            u32::MAX
        ]);
        let mut i = instance([0, 0, 1, 1]);
        i.params[2] = 1;
        i.params[3] = 1;
        let mut s = Vec::new();
        encode::begin(&mut s, 1);
        super::encode(&mut s, p::COVERAGE_SPANS, 0, 0, 3, 52, &[i]);
        assert!(stream::validate(&s[..], &r).is_ok());
    }
}
