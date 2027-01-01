//! Every pipeline of the catalog, drawn by the device and computed here from its definition in
//! docs/stream.md with numbers that cannot run over: the pixels must be the same.

use breengel_system::gpu::{self, abi};
use abi::{draw::{self, Instance}, format, pipeline as p, stream::encode, upload_source};

const W: i128 = 96;
const H: i128 = 64;

struct Random(u64);
impl Random {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        self.0 >> 20
    }
    fn within(&mut self, low: i64, high: i64) -> i32 {
        (low + (self.next() as i64).rem_euclid(high - low + 1)) as i32
    }
    fn bytes(&mut self, count: usize) -> Vec<u8> {
        (0..count).map(|_| self.next() as u8).collect()
    }
    fn color(&mut self) -> u32 {
        self.next() as u32
    }
}

/// Red, green, blue, and alpha.
type Pixel = [i128; 4];
fn split(word: u32) -> Pixel {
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

struct Picture {
    width: i128,
    height: i128,
    one: bool,
    bytes: Vec<u8>,
}
impl Picture {
    fn at(&self, x: i128, y: i128) -> Option<Pixel> {
        let inside = (0..self.width).contains(&x) && (0..self.height).contains(&y);
        let i = (y * self.width + x) as usize;
        inside.then(|| if self.one {
            [self.bytes[i].into(), 0, 0, 255]
        } else {
            [2, 1, 0, 3].map(|c| self.bytes[4 * i + c].into())
        })
    }
}

/// What a pipeline leaves at a pixel, or None where it leaves the pixel alone.
fn model(pipe: u32, word: u32, a: &[u32; 16], x: i128, y: i128, under: Pixel, source: &Picture, spans: &[u32]) -> Option<Pixel> {
    let color = split(word);
    let s = |i: usize| i128::from(a[i] as i32);
    let (dx, dy) = (x - s(0), y - s(1));
    let abs = i128::abs;
    Some(match pipe {
        p::SOLID => color,
        p::COPY => {
            let [r, g, b, alpha] = source.at(x + s(0), y + s(1))?;
            [r, g, b, if a[2] != 0 { 255 } else { alpha }]
        }
        p::COPY_SCALED => {
            let [r, g, b, alpha] = source.at(floor(dx, s(4)) + s(2), floor(dy, s(4)) + s(3))?;
            [r, g, b, if word & 1 != 0 { 255 } else { alpha }]
        }
        p::NEAREST_SCALED if (0..s(2)).contains(&dx) && (0..s(3)).contains(&dy) => source.at(dx * s(6) / s(2) + s(4), dy * s(7) / s(3) + s(5))?,
        p::BOX_FILTER if (0..s(2)).contains(&dx) && (0..s(3)).contains(&dy) => {
            let mut sum = [0; 3];
            let mut count = 0;
            for v in dy * s(7) / s(3)..(dy + 1) * s(7) / s(3) {
                for u in dx * s(6) / s(2)..(dx + 1) * s(6) / s(2) {
                    let texel = source.at(u + s(4), v + s(5))?;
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
            let mut t = source.at(dx + s(2), dy + s(3))?;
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
        p::COVERAGE => {
            let f = source.at(dx + s(2), dy + s(3))?;
            mix(color, if a[4] != 0 { f } else { [f[0]; 4] }, under)
        }
        p::BITMAP_TEXT => {
            let (column, row) = (floor(dx, s(6)), floor(dy, s(6)));
            if !(0..s(4)).contains(&column) || !(0..s(5)).contains(&row) {
                return None;
            }
            let f = if a[7] != 0 {
                source.at(s(2) + column, s(3) + row)?[0]
            } else {
                (source.at(s(2), s(3) + row)?[0] >> (s(4) - 1 - column) & 1) * 255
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
fn spans(random: &mut Random, width: u32, height: u32) -> Vec<u32> {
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

#[test]
fn the_device_draws_what_the_catalog_says() {
    let mut random = Random(20270101);
    let context = gpu::context_create_for(0).expect("a device");
    for target_format in [format::B8G8R8A8, format::R8G8B8A8] {
        let target = gpu::target_create(target_format, W as u32, H as u32).unwrap();
        let mut pixels: Vec<Pixel> = (0..W * H).map(|_| split(random.color())).collect();
        let mut words = Vec::new();
        encode::begin(&mut words, target);
        for (i, pixel) in pixels.iter().enumerate() {
            let (x, y) = (i as i32 % W as i32, i as i32 / W as i32);
            let word = (pixel[0] as u32) << 16 | (pixel[1] as u32) << 8 | pixel[2] as u32 | (pixel[3] as u32) << 24;
            encode::draw(&mut words, p::SOLID, word, &[[x, y, x + 1, y + 1]]);
        }
        assert_eq!(gpu::submit(context, &words).0, 0);
        let mut picture = |one: bool, random: &mut Random| {
            let (width, height) = (40u32, 30u32);
            let bytes = random.bytes((width * height) as usize * if one { 1 } else { 4 });
            let texture = gpu::texture_create(if one { format::R8 } else { format::B8G8R8A8 }, width, height).unwrap();
            let (stride, source) = if one { (width, upload_source::R8) } else { (4 * width, upload_source::B8G8R8A8) };
            assert_eq!(gpu::upload(context, texture, [0, 0, width, height], &bytes, stride, source, 1).0, 0);
            (texture, Picture { width: width.into(), height: height.into(), one, bytes })
        };
        let (colored, single) = (picture(false, &mut random), picture(true, &mut random));
        let extremes = [i32::MIN, i32::MAX, i32::MIN + 1, 1 << 30, -(1 << 30), 0, 1, 50];
        for round in 0..1600u32 {
            let pipe = round % p::COUNT;
            let mut near = |low, high| {
                if matches!(pipe, p::LINE | p::CIRCLE_FILL | p::CIRCLE_OUTLINE | p::ROUNDED_RECT | p::TRIANGLE) && round % 3 == 0 {
                    extremes[random.next() as usize % extremes.len()] as u32
                } else {
                    random.within(low, high) as u32
                }
            };
            let mut a = [0u32; 16];
            match pipe {
                p::SOLID => {}
                p::COPY => a[..2].fill_with(|| near(-30, 10)),
                p::COPY_SCALED => a[..2].fill_with(|| near(-20, 60)),
                p::LINE | p::TRIANGLE => a[..if pipe == p::LINE { 4 } else { 6 }].fill_with(|| near(-20, 110)),
                p::CIRCLE_FILL | p::CIRCLE_OUTLINE => a[..3].fill_with(|| near(-3, 70)),
                p::ROUNDED_RECT => a[..5].fill_with(|| near(-10, 60)),
                p::GRADIENT_V => (a[0], a[1], a[2]) = (near(-20, 40), if round % 5 == 0 { 1 << 30 } else { near(1, 90) }, 0),
                _ => a[..2].fill_with(|| near(-15, 70)),
            }
            let table = spans(&mut random, 24, 20);
            let mut buffer = 0;
            match pipe {
                p::COPY => a[2] = round / p::COUNT % 2,
                p::COPY_SCALED => a[2..5].copy_from_slice(&[3, 4, random.within(1, 5) as u32]),
                p::NEAREST_SCALED => a[2..8].copy_from_slice(&[random.within(1, 70) as u32, random.within(1, 50) as u32, 3, 2, 31, 27]),
                p::BOX_FILTER => a[2..8].copy_from_slice(&[random.within(1, 31) as u32, random.within(1, 27) as u32, 3, 2, 31, 27]),
                p::OVER | p::OVER_STRAIGHT => a[2..4].copy_from_slice(&[2, 5]),
                p::COVERAGE => a[2..5].copy_from_slice(&[2, 5, round / p::COUNT % 2]),
                p::BITMAP_TEXT if round / p::COUNT % 2 == 0 => a[2..8].copy_from_slice(&[1, 3, 5, 7, random.within(1, 4) as u32, 0]),
                p::BITMAP_TEXT => a[2..8].copy_from_slice(&[1, 3, 9, 16, random.within(1, 3) as u32, 1]),
                p::GRADIENT_V => a[2] = random.color(),
                p::COVERAGE_SPANS => {
                    a[2..4].copy_from_slice(&[24, 20]);
                    buffer = gpu::buffer_create(4 * table.len() as u64).unwrap();
                    let bytes: Vec<u8> = table.iter().flat_map(|w| w.to_le_bytes()).collect();
                    let len = bytes.len() as u32;
                    assert_eq!(gpu::upload(context, buffer, [0, 0, len, 1], &bytes, len, upload_source::R8, 2).0, 0);
                }
                _ => {}
            }
            let color = match pipe {
                p::OVER | p::OVER_STRAIGHT => random.within(0, 3) as u32,
                p::COPY_SCALED => random.within(0, 1) as u32,
                _ => random.color(),
            };
            let (x, y) = (random.within(-5, 50), random.within(-5, 30));
            let rect = [x, y, x + random.within(1, 90), y + random.within(1, 60)];
            let mut words = Vec::new();
            encode::begin(&mut words, target);
            let (texture, source) = match pipe {
                p::BITMAP_TEXT => &single,
                p::COVERAGE if a[4] == 0 => &single,
                _ => &colored,
            };
            if pipe == p::SOLID {
                encode::draw(&mut words, pipe, color, &[rect]);
            } else {
                let texture = if draw::sampled(pipe) { *texture } else { 0 };
                let data = if buffer != 0 { 4 * table.len() as u32 } else { 0 };
                draw::encode(&mut words, pipe, color, texture, buffer, data, &[Instance { rect, params: a }]);
            }
            let (result, refusal) = gpu::submit(context, &words);
            assert_eq!(result, 0, "pipeline {pipe} {a:?}: {refusal:?}");
            for py in rect[1].max(0).into()..i128::from(rect[3]).min(H) {
                for px in rect[0].max(0).into()..i128::from(rect[2]).min(W) {
                    let pixel = &mut pixels[(py * W + px) as usize];
                    if let Some(new) = model(pipe, color, &a, px, py, *pixel, source, &table) {
                        *pixel = new;
                    }
                }
            }
            if round % 16 == 15 || round < 64 {
                let mut read = vec![0; (4 * W * H) as usize];
                let result = gpu::readback(target, [0, 0, W as u32, H as u32], &mut read, 4 * W as u32, &mut [0; abi::record::SIZE]);
                assert_eq!(result, 0);
                let order = if target_format == format::B8G8R8A8 { [2, 1, 0, 3] } else { [0, 1, 2, 3] };
                for (i, (got, want)) in read.chunks(4).zip(&pixels).enumerate() {
                    let got = order.map(|c| i128::from(got[c]));
                    assert_eq!(got, *want, "round {round}, pipeline {pipe} {a:?} color {color:#x} in {rect:?}, at {}, {}", i as i128 % W, i as i128 / W);
                }
            }
            if buffer != 0 {
                gpu::resource_destroy(buffer);
            }
        }
    }
}
