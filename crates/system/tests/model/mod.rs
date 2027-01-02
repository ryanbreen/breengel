//! The catalog's pipelines, computed from their definitions in docs/stream.md with numbers that cannot run over.
#![allow(dead_code)]

use breengel_system::gpu::abi::{draw, pipeline as p};

pub struct Random(pub u64);
impl Random {
    pub fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        self.0 >> 20
    }
    pub fn within(&mut self, low: i64, high: i64) -> i32 {
        (low + (self.next() as i64).rem_euclid(high - low + 1)) as i32
    }
    pub fn bytes(&mut self, count: usize) -> Vec<u8> {
        (0..count).map(|_| self.next() as u8).collect()
    }
    pub fn color(&mut self) -> u32 {
        self.next() as u32
    }
}

/// Red, green, blue, and alpha.
pub type Pixel = [i128; 4];
pub fn split(word: u32) -> Pixel {
    [16, 8, 0, 24].map(|shift| i128::from(word >> shift & 255))
}
fn div255(x: i128) -> i128 {
    (2 * x + 255) / 510
}
fn mix(color: Pixel, coverage: Pixel, under: Pixel) -> Pixel {
    let c = |i: usize| div255(coverage[i] * color[i] + (255 - coverage[i]) * under[i]);
    [c(0), c(1), c(2), 255]
}
fn floor(a: i128, b: i128) -> i128 {
    a.div_euclid(b)
}

pub struct Picture {
    pub width: i128,
    pub height: i128,
    pub one: bool,
    pub bytes: Vec<u8>,
}
impl Picture {
    /// Nothing may ever look outside: a stream that would is refused.
    pub fn at(&self, x: i128, y: i128) -> Pixel {
        assert!((0..self.width).contains(&x) && (0..self.height).contains(&y), "a texel at {x}, {y} of {} by {}", self.width, self.height);
        let i = (y * self.width + x) as usize;
        if self.one {
            [self.bytes[i].into(), 0, 0, 255]
        } else {
            [2, 1, 0, 3].map(|c| self.bytes[4 * i + c].into())
        }
    }
}

/// What a pipeline leaves at a pixel, or None where it leaves the pixel alone.
pub fn model(pipe: u32, word: u32, a: &[u32; 16], x: i128, y: i128, under: Pixel, source: &Picture, spans: &[u32]) -> Option<Pixel> {
    let color = split(word);
    let s = |i: usize| i128::from(a[i] as i32);
    let (dx, dy) = (x - s(0), y - s(1));
    let abs = i128::abs;
    Some(match pipe {
        p::SOLID => color,
        p::COPY => {
            let [r, g, b, alpha] = source.at(x + s(0), y + s(1));
            [r, g, b, if a[2] != 0 { 255 } else { alpha }]
        }
        p::COPY_SCALED => {
            let [r, g, b, alpha] = source.at(floor(dx, s(4)) + s(2), floor(dy, s(4)) + s(3));
            [r, g, b, if word & 1 != 0 { 255 } else { alpha }]
        }
        p::NEAREST_SCALED if (0..s(2)).contains(&dx) && (0..s(3)).contains(&dy) => source.at(dx * s(6) / s(2) + s(4), dy * s(7) / s(3) + s(5)),
        p::BOX_FILTER if (0..s(2)).contains(&dx) && (0..s(3)).contains(&dy) => {
            let mut sum = [0; 3];
            let mut count = 0;
            for v in dy * s(7) / s(3)..(dy + 1) * s(7) / s(3) {
                for u in dx * s(6) / s(2)..(dx + 1) * s(6) / s(2) {
                    let texel = source.at(u + s(4), v + s(5));
                    for i in 0..3 {
                        sum[i] += texel[i];
                    }
                    count += 1;
                }
            }
            let mean = |i: usize| (2 * sum[i] + count) / (2 * count);
            [mean(0), mean(1), mean(2), 255]
        }
        p::OVER | p::OVER_STRAIGHT => {
            let mut t = source.at(dx + s(2), dy + s(3));
            if pipe == p::OVER && word & 1 != 0 {
                t[3] = 255;
            }
            if pipe == p::OVER_STRAIGHT {
                t = [div255(t[0] * t[3]), div255(t[1] * t[3]), div255(t[2] * t[3]), t[3]];
            }
            let mut out = [0, 1, 2, 3].map(|i| (t[i] + div255(under[i] * (255 - t[3]))).min(255));
            if word & 2 != 0 {
                out[3] = 255;
            }
            out
        }
        p::COVERAGE_OVER | p::SOLID_OVER => {
            let f = if pipe == p::SOLID_OVER { 255 } else { source.at(dx + s(2), dy + s(3))[0] };
            let t = color.map(|c| div255(c * f));
            [0, 1, 2, 3].map(|i| (t[i] + div255(under[i] * (255 - t[3]))).min(255))
        }
        p::COVERAGE => {
            let f = source.at(dx + s(2), dy + s(3));
            mix(color, if a[4] != 0 { f } else { [f[0]; 4] }, under)
        }
        p::BITMAP_TEXT => {
            let (column, row) = (floor(dx, s(6)), floor(dy, s(6)));
            if !(0..s(4)).contains(&column) || !(0..s(5)).contains(&row) {
                return None;
            }
            let f = if a[7] != 0 {
                source.at(s(2) + column, s(3) + row)[0]
            } else {
                (source.at(s(2), s(3) + row)[0] >> (s(4) - 1 - column) & 1) * 255
            };
            mix(color, [f; 4], under)
        }
        p::COVERAGE_SPANS if (0..s(2)).contains(&dx) && (0..s(3)).contains(&dy) => {
            let rows = 8 * a[3] as usize;
            let mut row = vec![0f32; a[2] as usize];
            for sub in 8 * dy as usize..8 * dy as usize + 8 {
                let (mut winding, mut start) = (0, 0f32);
                let mut span = |left: f32, right: f32| {
                    for (x, sum) in row.iter_mut().enumerate() {
                        let covered = right.min(x as f32 + 1.0) - left.max(x as f32);
                        *sum += covered.max(0.0);
                    }
                };
                for i in spans[sub]..spans[sub + 1] {
                    let entry = rows + 1 + 2 * i as usize;
                    let (at, before) = (f32::from_bits(spans[entry]), winding);
                    winding += spans[entry + 1] as i32;
                    if before == 0 { start = at } else if winding == 0 { span(start, at) }
                }
                if winding != 0 { span(start, a[2] as f32) }
            }
            mix(color, [(row[dx as usize] / 8.0 * 255.0).min(255.0) as i128; 4], under)
        }
        p::LINE => {
            let (ex, ey) = (s(2) - s(0), s(3) - s(1));
            let (px, py) = (dx * if ex < 0 { -1 } else { 1 }, dy * if ey < 0 { -1 } else { 1 });
            let (major, minor, k, j) = if abs(ex) >= abs(ey) { (abs(ex), abs(ey), px, py) } else { (abs(ey), abs(ex), py, px) };
            let on = (0..=major).contains(&k) && j == if major == 0 { 0 } else { (2 * k * minor + major) / (2 * major) };
            return on.then_some(color);
        }
        p::CIRCLE_FILL => return (s(2) >= 0 && dx * dx + dy * dy <= s(2) * s(2)).then_some(color),
        p::CIRCLE_OUTLINE => {
            let (u, v, r) = (abs(dx).max(abs(dy)), abs(dx).min(abs(dy)), s(2));
            let low = u * u - u + v * v;
            let on = if r == 0 { u == 0 } else { r > 0 && low <= r * r && r * r < low + 2 * u };
            return on.then_some(color);
        }
        p::ROUNDED_RECT => {
            let r = s(4).min(s(2) / 2).min(s(3) / 2);
            let inside = (0..s(2)).contains(&dx) && (0..s(3)).contains(&dy);
            let (u, v) = (dx.min(s(2) - 1 - dx), dy.min(s(3) - 1 - dy));
            let corner = u < r && v < r && (2 * (r - u) - 1).pow(2) + (2 * (r - v) - 1).pow(2) > (2 * r).pow(2);
            return (inside && !corner).then_some(color);
        }
        p::GRADIENT_V => {
            let (i, h, bottom) = (y - s(0), s(1), split(a[2]));
            if !(0..h).contains(&i) {
                return None;
            }
            if h == 1 { color } else { [0, 1, 2, 3].map(|c| (color[c] * (h - 1 - i) + bottom[c] * i + (h - 1) / 2) / (h - 1)) }
        }
        p::TRIANGLE => {
            let mut v = [[s(0), s(1)], [s(2), s(3)], [s(4), s(5)]];
            let cross = |a: [i128; 2], b: [i128; 2], c: [i128; 2]| (b[0] - a[0]) * (c[1] - 2 * a[1]) - (b[1] - a[1]) * (c[0] - 2 * a[0]);
            let area = cross(v[0], v[1], v[2].map(|n| 2 * n));
            if area < 0 {
                v.swap(1, 2);
            }
            let inside = (0..3).all(|i| {
                let (from, to) = (v[i], v[(i + 1) % 3]);
                let e = cross(from, to, [2 * x + 1, 2 * y + 1]);
                let top_left = to[1] < from[1] || (to[1] == from[1] && to[0] > from[0]);
                e > 0 || (e == 0 && top_left)
            });
            return (area != 0 && inside).then_some(color);
        }
        _ => return None,
    })
}

/// A table of crossings for glyph coverage: sorted, and closed on most rows. Places are in eighths of a
/// pixel, whose sums no order of adding can change.
pub fn spans(random: &mut Random, width: u32, height: u32) -> Vec<u32> {
    let (mut offsets, mut entries) = (vec![0u32], Vec::new());
    for _ in 0..8 * height {
        let mut places: Vec<i32> = (0..random.within(0, 6)).map(|_| random.within(-8, 8 * i64::from(width) + 8)).collect();
        places.sort();
        for place in places {
            entries.extend([(place as f32 / 8.0).to_bits(), if random.next() & 1 == 0 { 1 } else { u32::MAX }]);
        }
        offsets.push(entries.len() as u32 / 2);
    }
    offsets.extend(entries);
    offsets
}

/// The pixels of a `rect` whose texels a texture of `width` by `height` has: none outside it may be named.
pub fn footprint(pipe: u32, a: &[u32; 16], rect: [i32; 4], width: i64, height: i64) -> [i32; 4] {
    let s = |i: usize| i64::from(a[i] as i32);
    let have = match pipe {
        p::COPY => [-s(0), -s(1), width - s(0), height - s(1)],
        p::COPY_SCALED => [s(0) - s(2) * s(4), s(1) - s(3) * s(4), s(0) + (width - s(2)) * s(4), s(1) + (height - s(3)) * s(4)],
        p::OVER | p::OVER_STRAIGHT | p::COVERAGE | p::COVERAGE_OVER => [s(0) - s(2), s(1) - s(3), s(0) - s(2) + width, s(1) - s(3) + height],
        _ => return rect,
    };
    debug_assert!(draw::sampled(pipe));
    let r = rect.map(i64::from);
    let (x, y) = (r[0].max(have[0]), r[1].max(have[1]));
    [x, y, r[2].min(have[2]).max(x), r[3].min(have[3]).max(y)].map(|v| v as i32)
}
