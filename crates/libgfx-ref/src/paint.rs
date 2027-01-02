//! `PAINT` and `CLIP` of docs/stream.md on the CPU: what one pixel becomes. The floats are 32 bits wide, and every
//! sum and product is rounded by itself, in the order that is written here, because a device has to come to the same
//! bytes. Channels are red, green, blue, and alpha.

/// A texture, as far as a paint reads it.
pub struct Texels<'a>(pub &'a dyn Fn(u32, u32) -> [u32; 4]);

// The places in a block, as docs/stream.md has them.
const HOLE: usize = 20;
const MATRIX: usize = 32;
const OPACITY: usize = 38;
const COLOR: usize = 39;
const FROM: usize = 40;
const TAPS: usize = 44;
const COUNT: usize = 45;
const WORDS: usize = 46;

fn float(words: &[u32], at: usize) -> f32 {
    f32::from_bits(words[at])
}
fn floor(x: f32) -> f32 {
    // From 2^23 on a float has no fraction.
    if x.abs() < 8_388_608.0 { crate::float::floor(x) } else { x }
}
/// The square root, rounded to the nearest float: 64-bit numbers hold the square of a 32-bit one.
fn sqrt(x: f32) -> f32 {
    if x <= 0.0 { return 0.0; }
    let x = f64::from(x);
    let mut y = f64::from_bits((x.to_bits() >> 1) + (1023 << 51));
    for _ in 0..6 { y = 0.5 * (y + x / y); }
    y as f32
}
fn div255(x: u32) -> u32 {
    (x + 128 + ((x + 128) >> 8)) >> 8
}
fn split(word: u32) -> [u32; 4] {
    [word >> 16 & 255, word >> 8 & 255, word & 255, word >> 24]
}
fn unit(x: f32) -> f32 {
    x.max(0.0).min(1.0)
}

/// Where the middle of the pixel `(x, y)` is by the matrix at `at`.
fn place(words: &[u32], at: usize, x: f32, y: f32) -> [f32; 2] {
    let m = |i: usize| float(words, at + i);
    [m(0) * x + m(1) * y + m(2), m(3) * x + m(4) * y + m(5)]
}

/// How much of a pixel at `(u, v)` a box with round corners has, from 0 to 1.
fn boxed(words: &[u32], at: usize, scale: [f32; 2], u: f32, v: f32) -> f32 {
    let b = |i: usize| float(words, at + i);
    let along = |low: f32, high: f32, at: f32, scale: f32| {
        unit((at - low) * scale + 0.5) + unit((high - at) * scale + 0.5) - 1.0
    };
    let mut cover = along(b(0), b(2), u, scale[0]).max(0.0) * along(b(1), b(3), v, scale[1]).max(0.0);
    for corner in 0..4 {
        let (rx, ry) = (b(4 + 2 * corner), b(5 + 2 * corner));
        let dx = if corner == 0 || corner == 3 { b(0) + rx - u } else { u - (b(2) - rx) };
        let dy = if corner < 2 { b(1) + ry - v } else { v - (b(3) - ry) };
        if dx > 0.0 && dy > 0.0 && rx > 0.0 && ry > 0.0 {
            let (px, py) = (dx / rx, dy / ry);
            let k = sqrt(px * px + py * py);
            let (gx, gy) = (px / (rx * scale[0]), py / (ry * scale[1]));
            let g = sqrt(gx * gx + gy * gy);
            cover = cover.min(unit((1.0 - k) * k / g + 0.5));
        }
    }
    cover
}

/// A shape's coverage of a pixel, from 0 to 255. `hole` is where its second box is.
fn coverage(words: &[u32], hole: Option<usize>, x: f32, y: f32) -> u32 {
    let [u, v] = place(words, 0, x, y);
    let scale = [float(words, 18), float(words, 19)];
    let mut cover = boxed(words, 6, scale, u, v);
    if let Some(hole) = hole {
        cover *= 1.0 - boxed(words, hole, scale, u, v);
    }
    (cover * 255.0 + 0.5) as u32
}

/// What is left of `new` over `old` where clips hold, each `SHAPE` words of `clips`.
pub fn clipped(clips: &[u32], x: u32, y: u32, new: [u32; 4], old: [u32; 4]) -> [u32; 4] {
    let mut k = 255;
    for clip in clips.chunks_exact(20) {
        k = div255(k * coverage(clip, None, x as f32 + 0.5, y as f32 + 0.5));
    }
    [0, 1, 2, 3].map(|i| div255(k * new[i] + (255 - k) * old[i]))
}

/// The error function, by formula 7.1.27 of Abramowitz and Stegun's handbook.
fn erf(x: f32) -> f32 {
    let a = x.abs().min(16.0);
    let p = 1.0 + a * (0.278_393 + a * (0.230_389 + a * (0.000_972 + a * 0.078_108)));
    let p = p * p;
    let e = 1.0 - 1.0 / (p * p);
    if x < 0.0 { -e } else { e }
}

fn shadow(words: &[u32], u: f32, v: f32) -> f32 {
    let [w, h, r, k] = [0, 1, 2, 3].map(|i| float(words, FROM + i));
    let between = |low: f32, high: f32| 0.5 * (erf(high * k) - erf(low * k));
    if r == 0.0 {
        return between(u - w, u + w) * between(v - h, v + h);
    }
    // The rows that count, in strips, each as wide as the shape is in its middle.
    const STRIPS: u32 = 16;
    let reach = 2.25 / k;
    let (top, bottom) = ((v - reach).max(-h).min(h), (v + reach).max(-h).min(h));
    let step = (bottom - top) / STRIPS as f32;
    let (mut sum, mut last) = (0.0f32, erf((v - top) * k));
    for i in 0..STRIPS {
        let middle = top + (i as f32 + 0.5) * step;
        let next = erf((v - (top + (i + 1) as f32 * step)) * k);
        let over = (middle.abs() - (h - r)).max(0.0);
        let half = w - r + sqrt((r * r - over * over).max(0.0));
        sum += 0.5 * (last - next) * between(u - half, u + half);
        last = next;
    }
    unit(sum)
}

fn gradient(source: u32, repeat: bool, words: &[u32], u: f32, v: f32) -> [u32; 4] {
    let mut t = match source {
        1 => u,
        2 => sqrt(u * u + v * v),
        _ => {
            let (a, b) = (u.abs(), v.abs());
            let (long, short) = (a.max(b), a.min(b));
            let r = if long == 0.0 { 0.0 } else { short / long };
            let q = r * r;
            let p = 0.159_151_32 + q * (-0.052_938_566 + q * (0.030_802_904 + q * (-0.018_529_838 + q * (0.008_379_072 + q * -0.001_865_152_1))));
            let mut t = r * p;
            if b > a { t = 0.25 - t; }
            if u < 0.0 { t = 0.5 - t; }
            if v < 0.0 { t = 1.0 - t; }
            t
        }
    };
    if repeat { t -= floor(t); }
    let count = words[COUNT] as usize;
    let stop = |i: usize| &words[WORDS + 3 * i..WORDS + 3 * i + 3];
    let mut i = 0;
    while i < count && t >= float(stop(i), 0) { i += 1; }
    if i == 0 { return split(stop(0)[2]); }
    if i == count { return split(stop(count - 1)[2]); }
    let (from, to) = (split(stop(i - 1)[2]), split(stop(i)[2]));
    let w = unit((t - float(stop(i - 1), 0)) * float(stop(i), 1));
    [0, 1, 2, 3].map(|c| (from[c] as f32 + (to[c] as f32 - from[c] as f32) * w + 0.5) as u32)
}

/// One sample of a picture at `(u, v)`, in 256ths.
fn sample(flags: u32, words: &[u32], texels: &Texels, u: f32, v: f32) -> [u32; 4] {
    let (repeat, nearest) = (flags & 1 << 7 != 0, flags & 1 << 8 != 0);
    // The two texels on one axis, and how much of the second in 256ths.
    let axis = |at: f32, low: u32, high: u32| -> [u32; 3] {
        let size = (high - low) as f32;
        let mut at = at - low as f32;
        if !nearest { at -= 0.5; }
        if repeat { at -= floor(at / size) * size; }
        at = at.max(-1.0).min(size);
        let first = floor(at);
        let part = if nearest { 0 } else { ((at - first) * 256.0) as u32 };
        let first = first as i32;
        let last = (high - low) as i32 - 1;
        if repeat {
            // Half a texel before the first is the last one, and so is what rounding leaves at the end.
            let first = if first < 0 { last } else { first.min(last) };
            return [low + first as u32, low + if first == last { 0 } else { first as u32 + 1 }, part];
        }
        [low + first.max(0).min(last) as u32, low + (first + 1).max(0).min(last) as u32, part]
    };
    let [x0, x1, fx] = axis(u, words[FROM], words[FROM + 2]);
    let [y0, y1, fy] = axis(v, words[FROM + 1], words[FROM + 3]);
    let at = |x, y| (texels.0)(x, y);
    let (a, b, c, d) = (at(x0, y0), at(x1, y0), at(x0, y1), at(x1, y1));
    [0, 1, 2, 3].map(|i| {
        let (top, bottom) = (a[i] * (256 - fx) + b[i] * fx, c[i] * (256 - fx) + d[i] * fx);
        (top * (256 - fy) + bottom * fy + 128) >> 8
    })
}

fn picture(flags: u32, words: &[u32], texels: &Texels, x: f32, y: f32) -> [u32; 4] {
    let n = words[TAPS];
    let mut sum = [0u32; 4];
    for j in 0..n {
        for i in 0..n {
            let off = |i: u32| (i as f32 + 0.5) / n as f32 - 0.5;
            let [u, v] = place(words, MATRIX, x + off(i), y + off(j));
            let one = sample(flags, words, texels, u, v);
            for c in 0..4 { sum[c] += one[c]; }
        }
    }
    let count = 256 * n * n;
    let mut s = sum.map(|v| (v + count / 2) / count);
    if flags & 1 << 9 != 0 { s[3] = 255; }
    if flags & (1 << 10 | 1 << 11) != 0 {
        let much = if flags & 1 << 10 != 0 { s[0] } else { s[3] };
        return split(words[COLOR]).map(|c| div255(c * much));
    }
    s
}

fn blur(flags: u32, words: &[u32], texels: &Texels, x: f32, y: f32) -> [u32; 4] {
    let [u, v] = place(words, MATRIX, x, y).map(|v| floor(v) as i32);
    let at = |i: i32| {
        let (u, v) = if flags & 1 << 13 != 0 { (u, v + i) } else { (u + i, v) };
        let inside = |v: i32, low: u32, high: u32| v.max(low as i32).min(high as i32 - 1) as u32;
        (texels.0)(inside(u, words[FROM], words[FROM + 2]), inside(v, words[FROM + 1], words[FROM + 3]))
    };
    let mut sum = at(0).map(|v| v * words[WORDS]);
    for i in 1..words[COUNT] as i32 {
        let (a, b) = (at(-i), at(i));
        for c in 0..4 { sum[c] += (a[c] + b[c]) * words[WORDS + i as usize]; }
    }
    sum.map(|v| (v + 32_768) >> 16)
}

type Three = [f32; 3];
fn lum(c: Three) -> f32 {
    0.3 * c[0] + 0.59 * c[1] + 0.11 * c[2]
}
fn with_lum(c: Three, l: f32) -> Three {
    let d = l - lum(c);
    let mut c = c.map(|v| v + d);
    let l = lum(c);
    let (low, high) = (c[0].min(c[1]).min(c[2]), c[0].max(c[1]).max(c[2]));
    if low < 0.0 { c = c.map(|v| l + (v - l) * l / (l - low)); }
    if high > 1.0 { c = c.map(|v| l + (v - l) * (1.0 - l) / (high - l)); }
    c
}
fn sat(c: Three) -> f32 {
    c[0].max(c[1]).max(c[2]) - c[0].min(c[1]).min(c[2])
}
fn with_sat(c: Three, s: f32) -> Three {
    let (low, range) = (c[0].min(c[1]).min(c[2]), sat(c));
    c.map(|v| if range > 0.0 { (v - low) * s / range } else { 0.0 })
}

/// The mix of a backdrop and a source, both without alpha, by W3C's Compositing and Blending.
fn mixed(mode: u32, b: Three, s: Three) -> Three {
    match mode {
        12 => return with_lum(with_sat(s, sat(b)), lum(b)),
        13 => return with_lum(with_sat(b, sat(s)), lum(b)),
        14 => return with_lum(s, lum(b)),
        15 => return with_lum(b, lum(s)),
        _ => {}
    }
    let hard = |b: f32, s: f32| if s <= 0.5 { b * (2.0 * s) } else { let t = 2.0 * s - 1.0; b + t - b * t };
    [0, 1, 2].map(|i| {
        let (b, s) = (b[i], s[i]);
        match mode {
            1 => b * s,
            2 => b + s - b * s,
            3 => hard(s, b),
            4 => b.min(s),
            5 => b.max(s),
            6 => if b == 0.0 { 0.0 } else if s >= 1.0 { 1.0 } else { (b / (1.0 - s)).min(1.0) },
            7 => if b >= 1.0 { 1.0 } else if s == 0.0 { 0.0 } else { 1.0 - ((1.0 - b) / s).min(1.0) },
            8 => hard(b, s),
            9 => if s <= 0.5 { b - (1.0 - 2.0 * s) * b * (1.0 - b) } else {
                let d = if b <= 0.25 { ((16.0 * b - 12.0) * b + 4.0) * b } else { sqrt(b) };
                b + (2.0 * s - 1.0) * (d - b)
            },
            10 => (b - s).abs(),
            11 => b + s - 2.0 * b * s,
            _ => s,
        }
    })
}

/// Put the premultiplied `s` on `d`.
fn blend(mode: u32, s: [u32; 4], d: [u32; 4]) -> [u32; 4] {
    match mode {
        0 => [0, 1, 2, 3].map(|i| (s[i] + div255(d[i] * (255 - s[3]))).min(255)),
        16 => [0, 1, 2, 3].map(|i| (s[i] + d[i]).min(255)),
        17 => d.map(|v| div255(v * s[3])),
        18 => d.map(|v| div255(v * (255 - s[3]))),
        _ => {
            let (sf, df) = (s.map(|v| v as f32 / 255.0), d.map(|v| v as f32 / 255.0));
            let straight = |c: [f32; 4]| [0, 1, 2].map(|i| if c[3] > 0.0 { (c[i] / c[3]).min(1.0) } else { 0.0 });
            let (sa, da) = (sf[3], df[3]);
            let both = mixed(mode, straight(df), straight(sf));
            let out = |v: f32| unit(v) * 255.0 + 0.5;
            let c = |i: usize| out(sf[i] * (1.0 - da) + df[i] * (1.0 - sa) + sa * da * both[i]) as u32;
            [c(0), c(1), c(2), out(sa + da - sa * da) as u32]
        }
    }
}

/// What a `PAINT` makes of the pixel `(x, y)`, which was `under`.
pub fn paint(source: u32, flags: u32, words: &[u32], texels: &Texels, x: u32, y: u32, under: [u32; 4]) -> [u32; 4] {
    let (x, y) = (x as f32 + 0.5, y as f32 + 0.5);
    let much = div255(coverage(words, (flags & 1 << 5 != 0).then_some(HOLE), x, y) * words[OPACITY]);
    let color = match source {
        0 => split(words[COLOR]),
        1..=3 => {
            let [u, v] = place(words, MATRIX, x, y);
            gradient(source, flags & 1 << 7 != 0, words, u, v)
        }
        4 => picture(flags, words, texels, x, y),
        5 => {
            let [u, v] = place(words, MATRIX, x, y);
            let f = shadow(words, u, v);
            let f = if flags & 1 << 12 != 0 { 1.0 - f } else { f };
            let f = (unit(f) * 255.0 + 0.5) as u32;
            split(words[COLOR]).map(|c| div255(c * f))
        }
        _ => blur(flags, words, texels, x, y),
    };
    let mut out = blend(flags & 31, color.map(|c| div255(c * much)), under);
    if flags & 1 << 6 != 0 { out[3] = 255; }
    out
}
