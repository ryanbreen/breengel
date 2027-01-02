//! Random streams, and good ones with damage in them, as a stranger might send them. Each is taken or
//! refused as the validator says. What is taken is drawn by the device and computed here, from the words
//! alone, by the model of the catalog, which `libgfx-ref` has to agree with wherever it draws the same. The
//! pixels must be the same, also of what was there before a refusal.
//!
//! `STREAMS` is how many (3,000), and `SEED` where to begin. With Metal's own checks, which end the program
//! at a fault: `MTL_DEBUG_LAYER=1 MTL_SHADER_VALIDATION=1 MTL_SHADER_VALIDATION_ABORT_ON_FAULT=1`. The device
//! of a virtual machine hangs under the second of them as soon as any shader reads a buffer. There,
//! `MTL_SHADER_VALIDATION_GLOBAL_MEMORY`, `_TEXTURE_USAGE`, and `_RESOURCE_USAGE` have to be 0, and the model
//! stands in: it fails where a stream that was taken reads outside a texture or a table.

mod model;

use std::collections::BTreeMap;

use breengel_system::gpu::{self, abi};
use abi::{draw::{self, Instance}, errno, format, paint::{self, blend, block, flags, source}, pipeline as p, stream::{self, cmd, encode, SourceInfo, TargetInfo}, upload_source};
#[cfg(test)]
use abi::{limits, stream::Blending};
use libgfx_ref::{blit, paint as reference_paint, color::Color, framebuf::{Format, FrameBuf, Rect}, shapes};
use model::{footprint, model, split, Picture, Pixel, Random};

/// A target or a texture, with what it holds: red, green, blue, and alpha.
struct Image {
    target: bool,
    format: u32,
    width: i32,
    height: i32,
    pixels: Vec<Pixel>,
}
impl Image {
    fn picture(&self) -> Picture {
        let one = self.format == format::R8;
        let bytes = self.pixels.iter().flat_map(|&[r, g, b, a]| if one { vec![r as u8] } else { vec![b as u8, g as u8, r as u8, a as u8] });
        Picture { width: self.width.into(), height: self.height.into(), one, bytes: bytes.collect() }
    }
    /// For the reference. Alpha is the fourth byte, which only a premultiplied format keeps.
    fn frame(&self, premultiplied: bool) -> FrameBuf {
        let bytes: Vec<u8> = self.pixels.iter().flat_map(|&[r, g, b, a]| [b as u8, g as u8, r as u8, a as u8]).collect();
        let (width, height) = (self.width as usize, self.height as usize);
        FrameBuf::over(bytes, width, height, 4 * width, if premultiplied { Format::BGRA_PREMULTIPLIED } else { Format::BGRX }).expect("a frame")
    }
}

pub struct World {
    context: u64,
    images: BTreeMap<u64, Image>,
    targets: Vec<u64>,
    colored: Vec<u64>,
    single: Vec<u64>,
    /// Rectangles in the first, and glyphs in the second.
    buffers: BTreeMap<u64, Vec<u32>>,
    /// Where each glyph's table is, and its size.
    glyphs: Vec<(u32, u32, u32)>,
    /// The clips that hold.
    holds: Vec<u32>,
}
impl stream::Resolver for World {
    fn target(&self, handle: u64) -> Option<TargetInfo> {
        let i = self.images.get(&handle).filter(|i| i.target)?;
        Some(TargetInfo { width: i.width as u32, height: i.height as u32, invalid: false, format: i.format })
    }
    fn source(&self, handle: u64) -> Option<SourceInfo> {
        let i = self.images.get(&handle)?;
        Some(SourceInfo { width: i.width as u32, height: i.height as u32, invalid: false, format: i.format })
    }
    fn buffer_size(&self, handle: u64) -> Option<u64> {
        self.buffers.get(&handle).map(|b| b.len() as u64 * 4)
    }
    fn buffer_rect(&self, handle: u64, offset: u64) -> [i32; 4] {
        let at = offset as usize / 4;
        core::array::from_fn(|i| self.buffers[&handle][at + i] as i32)
    }
    fn buffer_word(&self, handle: u64, offset: u64) -> u32 {
        self.buffers[&handle][offset as usize / 4]
    }
}

fn bytes(words: &[u32]) -> Vec<u8> {
    words.iter().flat_map(|w| w.to_le_bytes()).collect()
}

impl World {
    fn new(random: &mut Random) -> Self {
        let context = gpu::context_create_for(0).expect("a device");
        let mut world = World { context, images: BTreeMap::new(), targets: vec![], colored: vec![], single: vec![], buffers: BTreeMap::new(), glyphs: vec![], holds: vec![] };
        for (width, height, format) in [(48, 32, format::B8G8R8A8), (21, 37, format::B8G8R8A8), (32, 20, format::R8G8B8A8)] {
            let handle = gpu::target_create(format, width, height).unwrap();
            world.targets.push(handle);
            let pixels = vec![[0; 4]; (width * height) as usize];
            world.images.insert(handle, Image { target: true, format, width: width as i32, height: height as i32, pixels });
        }
        for (width, height, format) in [(40, 30, format::B8G8R8A8), (16, 16, format::R8G8B8A8), (1, 1, format::B8G8R8A8), (40, 30, format::R8), (9, 40, format::R8)] {
            let handle = gpu::texture_create(format, width, height).unwrap();
            let size = format::bytes(format);
            let mut data = random.bytes((width * height * size) as usize);
            if world.colored.is_empty() {
                // One of them is premultiplied, as the sources of `OVER` are meant to be.
                data.chunks_mut(4).for_each(|p| (0..3).for_each(|i| p[i] = p[i].min(p[3])));
            }
            let source = match format { format::R8 => upload_source::R8, format::R8G8B8A8 => upload_source::R8G8B8A8, _ => upload_source::B8G8R8A8 };
            assert_eq!(gpu::upload(context, handle, [0, 0, width, height], &data, width * size, source, 1).0, 0);
            let order = if format == format::R8G8B8A8 { [0, 1, 2, 3] } else { [2, 1, 0, 3] };
            let pixels = data.chunks(size as usize).map(|b| if size == 1 { [b[0].into(), 0, 0, 255] } else { order.map(|i: usize| b[i].into()) }).collect();
            world.images.insert(handle, Image { target: false, format, width: width as i32, height: height as i32, pixels });
            if size == 1 { &mut world.single } else { &mut world.colored }.push(handle);
        }
        let rects: Vec<u32> = (0..64).flat_map(|i| {
            let (x, y) = (random.within(-20, 50), random.within(-20, 40));
            // One of them is turned inside out, and one is as large as can be.
            let (w, h) = match i { 40 => (-1, 5), 50 => (i32::MAX - 60, i32::MAX - 60), _ => (random.within(0, 30), random.within(0, 30)) };
            [x, y, x + w, y + h].map(|v| v as u32)
        }).collect();
        let mut tables = Vec::new();
        for (width, height) in [(24, 20), (7, 3), (1, 1), (60, 40)] {
            world.glyphs.push((4 * tables.len() as u32, width, height));
            tables.extend(model::spans(random, width, height));
        }
        // What is no table: crossings that are not sorted.
        world.glyphs.push((4 * tables.len() as u32, 8, 1));
        tables.extend([0, 2, 2, 2, 2, 2, 2, 2, 2, 5f32.to_bits(), 1, 3f32.to_bits(), u32::MAX]);
        for words in [rects, tables] {
            let data = bytes(&words);
            let handle = gpu::buffer_create(data.len() as u64).unwrap();
            assert_eq!(gpu::upload(context, handle, [0, 0, data.len() as u32, 1], &data, data.len() as u32, upload_source::R8, 2).0, 0);
            world.buffers.insert(handle, words);
        }
        world
    }

    fn buffer(&self, n: usize) -> u64 {
        *self.buffers.keys().nth(n).expect("two buffers")
    }

    /// A stream that is good, or nearly.
    fn stream(&self, random: &mut Random) -> Vec<u32> {
        let mut words = Vec::new();
        let any = |random: &mut Random, of: &[u64]| of[random.next() as usize % of.len()];
        let mut target = any(random, &self.targets);
        encode::begin(&mut words, target);
        for _ in 0..random.within(1, 7) {
            let (width, height) = (self.images[&target].width.into(), self.images[&target].height.into());
            let rect = |random: &mut Random| {
                let (x, y) = (random.within(-9, width), random.within(-9, height));
                [x, y, x + random.within(0, 40), y + random.within(0, 30)]
            };
            match random.next() % 28 {
                20 | 21 => self.clips(random, &mut words),
                22..=27 => self.paint_command(random, &mut words, target, rect),
                0 => {
                    target = any(random, &self.targets);
                    encode::begin(&mut words, target);
                }
                1 => encode::clear(&mut words, random.color()),
                2 | 3 => words.extend([cmd::SCISSOR, 6].into_iter().chain(rect(random).map(|v| v as u32))),
                4 => {
                    let rects: Vec<_> = (0..random.within(0, 5)).map(|_| rect(random)).collect();
                    encode::draw(&mut words, p::SOLID, random.color(), &rects);
                }
                5 => encode::draw_buffer(&mut words, p::SOLID, random.color(), self.buffer(0), 16 * random.within(0, 55) as u32, random.within(0, 9) as u32),
                6 | 7 => {
                    let source = if random.next() % 3 == 0 { any(random, &self.targets) } else { any(random, &self.colored) };
                    let from = &self.images[&source];
                    let mixed = random.next() % 16 == 0;
                    let fits: Vec<u64> = self.targets.iter().copied().filter(|t| mixed || self.images[t].format == from.format).collect();
                    let to = any(random, &fits);
                    let (sx, sy) = (random.within(0, from.width.into()), random.within(0, from.height.into()));
                    let (w, h) = (random.within(0, (from.width - sx).into()), random.within(0, (from.height - sy).into()));
                    encode::copy(&mut words, source, [sx, sy, w, h].map(|v| v as u32), to, [random.within(0, 30) as u32, random.within(0, 30) as u32]);
                }
                8 => {
                    let source = self.source(random, target);
                    let from = &self.images[&source];
                    let instances: Vec<_> = (0..random.within(0, 4)).map(|_| {
                        let [x, y, _, _] = rect(random);
                        let (sx, sy) = (random.within(0, from.width.into()), random.within(0, from.height.into()));
                        [x, y, x + random.within(0, (from.width - sx).into()), y + random.within(0, (from.height - sy).into()), sx, sy]
                    }).collect();
                    encode::draw_sampled(&mut words, p::COPY, source, &instances);
                }
                _ => self.draw(random, &mut words, target, rect),
            }
        }
        words
    }

    /// Something to read for a draw into `target`, which is hardly ever that target itself.
    fn source(&self, random: &mut Random, target: u64) -> u64 {
        let of = if random.next() % 4 == 0 { &self.targets } else { &self.colored };
        match of[random.next() as usize % of.len()] {
            same if same == target && random.next() % 16 != 0 => self.colored[0],
            other => other,
        }
    }

    /// The command with parameters, for any pipeline.
    fn draw(&self, random: &mut Random, words: &mut Vec<u32>, target: u64, mut rect: impl FnMut(&mut Random) -> [i32; 4]) {
        let pipe = random.next() as u32 % p::COUNT;
        let pick = |random: &mut Random, of: &[u64]| of[random.next() as usize % of.len()];
        let lcd = random.next() as u32 & 1;
        let texture = match pipe {
            p::COVERAGE if lcd == 0 => pick(random, &self.single),
            p::COVERAGE_OVER if lcd == 0 => pick(random, &self.single),
            p::BITMAP_TEXT => pick(random, &self.single),
            _ if draw::sampled(pipe) => self.source(random, target),
            _ => 0,
        };
        let glyph = self.glyphs[if random.next() % 50 == 0 { 4 } else { random.next() as usize % 4 }];
        let extremes = [i32::MIN, i32::MAX, i32::MIN + 1, 1 << 30, -(1 << 30), 0, 1, 50];
        let wild = random.next() % 5 == 0;
        let mut instances = Vec::new();
        for _ in 0..random.within(1, 4) {
            let mut a = [0u32; 16];
            let near = |random: &mut Random, low, high| {
                if wild && !draw::sampled(pipe) && pipe != p::COVERAGE_SPANS { extremes[random.next() as usize % extremes.len()] as u32 } else { random.within(low, high) as u32 }
            };
            let (from, size) = match self.images.get(&texture) {
                Some(image) => ([random.within(0, (image.width - 1).into()), random.within(0, (image.height - 1).into())], [image.width, image.height]),
                None => ([0; 2], [0; 2]),
            };
            let [w, h] = [0, 1].map(|i| random.within(1, (size[i] - from[i]).max(1).into()) as u32);
            let [tx, ty] = from.map(|v| v as u32);
            match pipe {
                p::COPY => (a[0], a[1], a[2]) = (near(random, -30, 10), near(random, -30, 10), lcd),
                p::COPY_SCALED => a[..5].copy_from_slice(&[near(random, -20, 40), near(random, -20, 40), tx, ty, random.within(1, 6) as u32]),
                p::NEAREST_SCALED => a[..8].copy_from_slice(&[near(random, -15, 30), near(random, -15, 30), random.within(1, 70) as u32, random.within(1, 50) as u32, tx, ty, w, h]),
                p::BOX_FILTER => a[..8].copy_from_slice(&[near(random, -15, 30), near(random, -15, 30), random.within(1, w.into()) as u32, random.within(1, h.into()) as u32, tx, ty, w, h]),
                p::OVER | p::OVER_STRAIGHT | p::COVERAGE_OVER => a[..4].copy_from_slice(&[near(random, -15, 40), near(random, -15, 40), tx, ty]),
                p::COVERAGE => a[..5].copy_from_slice(&[near(random, -15, 40), near(random, -15, 40), tx, ty, lcd]),
                p::BITMAP_TEXT => a[..8].copy_from_slice(&[near(random, -15, 40), near(random, -15, 40), tx, ty, if lcd == 0 { w.min(8) } else { w }, h, random.within(1, 4) as u32, lcd]),
                p::COVERAGE_SPANS => a[..5].copy_from_slice(&[near(random, -15, 40), near(random, -15, 40), glyph.1, glyph.2, glyph.0]),
                p::LINE | p::TRIANGLE => a[..if pipe == p::LINE { 4 } else { 6 }].fill_with(|| near(random, -20, 60)),
                p::CIRCLE_FILL | p::CIRCLE_OUTLINE => a[..3].fill_with(|| near(random, -3, 40)),
                p::ROUNDED_RECT => a[..5].fill_with(|| near(random, -5, 45)),
                p::GRADIENT_V => (a[0], a[1], a[2]) = (near(random, -20, 20), near(random, 1, 60), random.color()),
                _ => {}
            }
            let mut rect = rect(random);
            if texture != 0 && random.next() % 16 != 0 {
                rect = footprint(pipe, &a, rect, size[0].into(), size[1].into());
            }
            instances.push(Instance { rect, params: a });
        }
        let color = match pipe {
            p::OVER | p::OVER_STRAIGHT => random.within(0, 3) as u32,
            p::COPY_SCALED => lcd,
            _ => random.color(),
        };
        let (buffer, bytes) = if pipe == p::COVERAGE_SPANS { (self.buffer(1), 4 * self.buffers[&self.buffer(1)].len() as u32) } else { (0, 0) };
        draw::encode(words, pipe, color, texture, buffer, bytes, &instances);
    }

    /// A shape about as large as a target, by a matrix that moves, turns, and scales.
    fn shape(random: &mut Random) -> [u32; block::SHAPE] {
        let n = |random: &mut Random, low: i64, high: i64, of: f32| random.within(low, high) as f32 / of;
        let mut s = [0f32; block::SHAPE];
        let (x, y) = (n(random, -40, 120, 4.0), n(random, -40, 120, 4.0));
        if random.next() % 2 == 0 {
            let by = [1.0, 1.0, 0.5, 2.0][random.next() as usize % 4];
            (s[0], s[4], s[2], s[5]) = (by, by, n(random, -20, 20, 2.0), n(random, -20, 20, 2.0));
            (s[18], s[19]) = (1.0 / by, 1.0 / by);
        } else {
            s[..6].fill_with(|| n(random, -300, 300, 128.0));
            (s[2], s[5]) = (s[2] * 10.0, s[5] * 10.0);
            (s[18], s[19]) = (n(random, 1, 300, 64.0), n(random, 1, 300, 64.0));
        }
        let (w, h) = (n(random, 0, 160, 4.0), n(random, 0, 160, 4.0));
        (s[6], s[7], s[8], s[9]) = (x, y, x + w, y + h);
        if random.next() % 2 == 0 {
            s[10..18].fill_with(|| n(random, 0, 60, 4.0));
        }
        s.map(f32::to_bits)
    }

    fn clips(&self, random: &mut Random, words: &mut Vec<u32>) {
        let shapes: Vec<_> = (0..random.within(0, 3)).map(|_| Self::shape(random)).collect();
        paint::encode_clips(words, &shapes);
    }

    fn paint_command(&self, random: &mut Random, words: &mut Vec<u32>, target: u64, mut rect: impl FnMut(&mut Random) -> [i32; 4]) {
        let n = |random: &mut Random, low: i64, high: i64, of: f32| (random.within(low, high) as f32 / of).to_bits();
        let premultiplied = |random: &mut Random| {
            let [r, g, b, a] = split(random.color());
            [(a, 24), (r * a / 255, 16), (g * a / 255, 8), (b * a / 255, 0)].iter().map(|&(v, by)| (v as u32) << by).sum::<u32>()
        };
        let from = random.next() as u32 % source::COUNT;
        let mut b = vec![0; block::WORDS];
        b[..block::SHAPE].copy_from_slice(&Self::shape(random));
        let mut f = if random.next() % 2 == 0 { random.next() as u32 % blend::COUNT } else { 0 };
        f |= if random.next() % 3 == 0 { flags::OPAQUE } else { 0 };
        if random.next() % 4 == 0 {
            f |= flags::HOLE;
            b[block::HOLE..block::MATRIX].copy_from_slice(&Self::shape(random)[6..18]);
        }
        b[block::OPACITY] = if random.next() % 2 == 0 { 255 } else { random.next() as u32 % 256 };
        let of = [1.0, 64.0, 4096.0][random.next() as usize % 3];
        b[block::MATRIX..block::OPACITY].fill_with(|| n(random, -130, 130, of));
        let texture = match from {
            source::PICTURE if random.next() % 4 == 0 => self.single[random.next() as usize % 2],
            _ if source::samples(from) => self.source(random, target),
            _ => 0,
        };
        if source::stops(from) {
            f |= if random.next() % 3 == 0 { flags::REPEAT } else { 0 };
            let count = random.within(1, 6);
            let mut places: Vec<f32> = (0..count).map(|_| random.within(-4, 20) as f32 / 16.0).collect();
            places.sort_by(f32::total_cmp);
            b[block::COUNT] = count as u32;
            for i in 0..count as usize {
                let apart = if i == 0 { 0.0 } else { places[i] - places[i - 1] };
                b.extend([places[i].to_bits(), if apart > 0.0 { 1.0 / apart } else { 0.0f32 }.to_bits(), premultiplied(random)]);
            }
        } else if from == source::SHADOW {
            let (w, h) = (random.within(0, 30) as f32 / 2.0, random.within(0, 30) as f32 / 2.0);
            let r = if random.next() % 3 == 0 { 0.0 } else { w.min(h) * random.within(0, 4) as f32 / 4.0 };
            b[block::FROM..block::TAPS].copy_from_slice(&[w.to_bits(), h.to_bits(), r.to_bits(), n(random, 1, 200, 64.0)]);
            b[block::COLOR] = premultiplied(random);
            f |= if random.next() % 3 == 0 { flags::INSIDE } else { 0 };
        } else if texture != 0 {
            let image = &self.images[&texture];
            let (x, y) = (random.within(0, i64::from(image.width) - 1), random.within(0, i64::from(image.height) - 1));
            let (x1, y1) = (random.within(i64::from(x) + 1, image.width.into()), random.within(i64::from(y) + 1, image.height.into()));
            b[block::FROM..block::TAPS].copy_from_slice(&[x, y, x1, y1].map(|v| v as u32));
            if from == source::PICTURE {
                b[block::TAPS] = [1, 1, 1, 2, 3, 8][random.next() as usize % 6];
                for flag in [flags::REPEAT, flags::NEAREST, flags::SOLID] {
                    f |= if random.next() % 3 == 0 { flag } else { 0 };
                }
                if image.format == format::R8 || random.next() % 4 == 0 {
                    f |= if random.next() % 2 == 0 { flags::RED } else { flags::ALPHA };
                    b[block::COLOR] = premultiplied(random);
                }
            } else {
                let places = [1.0, 0.0, random.within(-20, 30) as f32, 0.0, 1.0, random.within(-20, 30) as f32];
                b[block::MATRIX..block::OPACITY].copy_from_slice(&places.map(f32::to_bits));
                f |= if random.next() % 2 == 0 { flags::DOWN } else { 0 };
                let count = random.within(1, paint::WEIGHTS as i64) as u32;
                let side = 65_536 / (2 * count);
                b[block::COUNT] = count;
                b.extend((0..count).map(|i| if i == 0 { 65_536 - 2 * side * (count - 1) } else { side }));
            }
        } else {
            b[block::COLOR] = premultiplied(random);
        }
        let rects: Vec<_> = (0..random.within(1, 3)).map(|_| rect(random)).collect();
        paint::encode(words, from, f, texture, &b, &rects);
    }

    /// Change, add, or take away words.
    fn damage(&self, random: &mut Random, words: &mut Vec<u32>) {
        for _ in 0..random.within(1, 2) {
            if words.is_empty() {
                break;
            }
            let at = random.next() as usize % words.len();
            match random.next() % 12 {
                0 => words.truncate(at),
                1 => words.insert(at, random.color()),
                2 => { words.remove(at); }
                3 => { let (from, to) = (at, (at + random.within(1, 24) as usize).min(words.len())); words.extend_from_within(from..to) }
                4 => words[at] = random.color(),
                5 | 6 => words[at] ^= 1 << (random.next() % 32),
                7 => words[at] = [0, 1, u32::MAX, i32::MAX as u32, i32::MIN as u32, 1 << 16, 1 << 14][random.next() as usize % 7],
                8 => words[at] = words[random.next() as usize % words.len()],
                9 => words[at] = words[at].wrapping_add(random.within(-3, 3) as u32),
                10 => words[at] = *self.images.keys().nth(random.next() as usize % self.images.len()).expect("images") as u32,
                _ => words[at] = random.within(-70, 70) as u32,
            }
        }
    }

    /// Draw a good stream here, from its words.
    fn paint(&mut self, words: &[u32], compared: &mut u64) {
        let handle = |at: usize| u64::from(words[at]) | u64::from(words[at + 1]) << 32;
        let rect = |at: usize| -> [i32; 4] { core::array::from_fn(|i| words[at + i] as i32) };
        let (mut target, mut scissor) = (0, None);
        self.holds.clear();
        let mut at = 0;
        while at < words.len() {
            let n = |i: usize| words[at + i] as usize;
            match words[at] {
                cmd::BEGIN => {
                    (target, scissor) = (handle(at + 2), None);
                    self.holds.clear();
                }
                paint::CLIP => self.holds = words[at + 3..at + n(1)].to_vec(),
                paint::PAINT => (0..n(6)).for_each(|i| {
                    let block = &words[at + paint::HEADER + 4 * n(6)..at + n(1)];
                    let source = self.images.get(&handle(at + 4)).map_or(Picture { width: 0, height: 0, one: false, bytes: vec![] }, Image::picture);
                    self.each(target, scissor, rect(at + paint::HEADER + 4 * i), |x, y, under| {
                        let texels = |x: u32, y: u32| source.at(x.into(), y.into()).map(|v| v as u32);
                        let under = under.map(|v| v as u32);
                        Some(reference_paint::paint(words[at + 2], words[at + 3], block, &reference_paint::Texels(&texels), x, y, under).map(i128::from))
                    });
                }),
                cmd::SCISSOR => scissor = Some(rect(at + 2)),
                cmd::CLEAR => self.one(target, scissor, p::SOLID, words[at + 2], 0, 0, [0, 0, 1 << 20, 1 << 20], &[0; 16], compared),
                cmd::DRAW => (0..n(4)).for_each(|i| self.one(target, scissor, p::SOLID, words[at + 3], 0, 0, rect(at + 5 + 4 * i), &[0; 16], compared)),
                cmd::DRAW_BUFFER => (0..n(7)).for_each(|i| {
                    let rect = stream::Resolver::buffer_rect(self, handle(at + 4), words[at + 6] as u64 + 16 * i as u64);
                    self.one(target, scissor, p::SOLID, words[at + 3], 0, 0, rect, &[0; 16], compared);
                }),
                cmd::DRAW_SAMPLED => (0..n(5)).for_each(|i| {
                    let base = at + 6 + 6 * i;
                    let mut a = [0; 16];
                    (a[0], a[1]) = (words[base + 4].wrapping_sub(words[base]), words[base + 5].wrapping_sub(words[base + 1]));
                    self.one(target, scissor, p::COPY, 0, handle(at + 3), 0, rect(base), &a, compared);
                }),
                draw::COMMAND => (0..n(9)).for_each(|i| {
                    let base = at + draw::HEADER + draw::INSTANCE * i;
                    let a = core::array::from_fn(|k| words[base + 4 + k]);
                    self.one(target, scissor, words[at + 2], words[at + 3], handle(at + 4), handle(at + 6), rect(base), &a, compared);
                }),
                cmd::COPY => {
                    let [sx, sy, w, h, dx, dy] = [4, 5, 6, 7, 10, 11].map(|i| words[at + i] as usize);
                    let from = &self.images[&handle(at + 2)];
                    let rows: Vec<Vec<Pixel>> = (0..if w == 0 { 0 } else { h }).map(|y| {
                        let first = (sy + y) * from.width as usize + sx;
                        from.pixels[first..first + w].to_vec()
                    }).collect();
                    let to = self.images.get_mut(&handle(at + 8)).expect("it was taken");
                    for (y, row) in rows.iter().enumerate() {
                        for (x, pixel) in row.iter().enumerate() {
                            if dx + x < to.width as usize && dy + y < to.height as usize {
                                to.pixels[(dy + y) * to.width as usize + dx + x] = *pixel;
                            }
                        }
                    }
                }
                code => panic!("command {code} was taken"),
            }
            at += words[at + 1] as usize;
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn one(&mut self, target: u64, scissor: Option<[i32; 4]>, pipe: u32, color: u32, texture: u64, buffer: u64, rect: [i32; 4], a: &[u32; 16], compared: &mut u64) {
        let image = &self.images[&target];
        let s = scissor.unwrap_or([0, 0, image.width, image.height]);
        let [x0, y0, x1, y1] = [rect[0].max(s[0]).max(0), rect[1].max(s[1]).max(0), rect[2].min(s[2]).min(image.width), rect[3].min(s[3]).min(image.height)];
        if x1 <= x0 || y1 <= y0 {
            return;
        }
        let source = self.images.get(&texture).map_or(Picture { width: 0, height: 0, one: false, bytes: vec![] }, Image::picture);
        let table = self.buffers.get(&buffer).map_or(&[][..], |words| &words[a[4] as usize / 4..]);
        let table = table.to_vec();
        let before = if self.holds.is_empty() { self.reference(image, [x0, y0, x1, y1], pipe, color, texture, a) } else { None };
        self.each(target, scissor, rect, |x, y, under| model(pipe, color, a, x.into(), y.into(), under, &source, &table));
        let image = &self.images[&target];
        let pixels = &image.pixels;
        if let Some(frame) = before {
            *compared += 1;
            for (i, (want, got)) in frame.memory().chunks(4).zip(pixels).enumerate() {
                let want = [want[2], want[1], want[0]].map(i128::from);
                assert_eq!(want, got[..3], "libgfx-ref and the model differ: pipeline {pipe} {a:?} color {color:#x} at {}, {}", i as i32 % image.width, i as i32 / image.width);
            }
        }
    }

    /// Give each pixel of `rect` that is drawn what `f` makes of it, as far as the clips let it.
    fn each(&mut self, target: u64, scissor: Option<[i32; 4]>, rect: [i32; 4], f: impl Fn(u32, u32, Pixel) -> Option<Pixel>) {
        let image = self.images.get_mut(&target).expect("it was taken");
        let s = scissor.unwrap_or([0, 0, image.width, image.height]);
        for y in rect[1].max(s[1]).max(0)..rect[3].min(s[3]).min(image.height) {
            for x in rect[0].max(s[0]).max(0)..rect[2].min(s[2]).min(image.width) {
                let pixel = &mut image.pixels[(y * image.width + x) as usize];
                let (x, y) = (x as u32, y as u32);
                if let Some(new) = f(x, y, *pixel) {
                    let bytes = |p: Pixel| p.map(|v| v as u32);
                    *pixel = if self.holds.is_empty() { new } else { reference_paint::clipped(&self.holds, x, y, bytes(new), bytes(*pixel)).map(i128::from) };
                }
            }
        }
    }

    /// The same draw by `libgfx-ref`, where that has it. Alpha is left to the model: an opaque surface has none.
    fn reference(&self, image: &Image, [x0, y0, x1, y1]: [i32; 4], pipe: u32, color: u32, texture: u64, a: &[u32; 16]) -> Option<FrameBuf> {
        let s = a.map(|v| v as i32);
        let [r, g, b, _] = split(color).map(|v| v as u8);
        let ink = Color::rgb(r, g, b);
        let mut frame = image.frame(pipe == p::OVER || pipe == p::OVER_STRAIGHT);
        frame.push_clip(Rect::new(x0, y0, x1 - x0, y1 - y0));
        let source = |premultiplied| self.images[&texture].frame(premultiplied);
        match pipe {
            p::SOLID => shapes::fill_rect(&mut frame, x0, y0, x1 - x0, y1 - y0, ink),
            p::LINE => shapes::draw_line(&mut frame, s[0], s[1], s[2], s[3], ink),
            p::CIRCLE_FILL => shapes::fill_circle(&mut frame, s[0], s[1], s[2], ink),
            p::CIRCLE_OUTLINE => shapes::draw_circle(&mut frame, s[0], s[1], s[2], ink),
            p::ROUNDED_RECT => shapes::rounded_rect(&mut frame, s[0], s[1], s[2], s[3], s[4], ink),
            p::GRADIENT_V => {
                let [r, g, b, _] = split(a[2]).map(|v| v as u8);
                shapes::gradient_v(&mut frame, 0, s[0], image.width, s[1], ink, Color::rgb(r, g, b));
            }
            p::COPY => blit::blit(&mut frame, &source(false), s[0].checked_neg()?, s[1].checked_neg()?),
            p::COPY_SCALED => {
                let origin = |at: i32, texel: i32| at.checked_sub(texel.checked_mul(s[4])?);
                blit::blit_scaled(&mut frame, &source(false), origin(s[0], s[2])?, origin(s[1], s[3])?, s[4]);
            }
            // The reference has no answer for a color above its alpha, where the sum stops at 255.
            p::OVER if color & 1 == 0 && self.images[&texture].pixels.iter().any(|p| p[..3].iter().any(|&c| c > p[3])) => return None,
            p::OVER => blit::blit_over(&mut frame, &source(color & 1 == 0), s[0].checked_sub(s[2])?, s[1].checked_sub(s[3])?),
            p::OVER_STRAIGHT => blit::blit_straight(&mut frame, &source(false), s[0].checked_sub(s[2])?, s[1].checked_sub(s[3])?),
            _ => return None,
        }
        Some(frame)
    }

    /// The first target with more than `few` pixels of 10,000, rounded up, that are further than `near` from what was
    /// computed here.
    /// The next streams begin with what the device has, so that what it is off by does not add up. `apart` counts the
    /// pixels that are right, off by 1, by 2, and by more.
    fn differs(&mut self, near: i128, few: usize, apart: &mut [u64; 4]) -> Option<String> {
        let mut wrong = None;
        for target in self.targets.clone() {
            let image = self.images.get_mut(&target).expect("a target");
            let (width, height) = (image.width as u32, image.height as u32);
            let mut read = vec![0; (4 * width * height) as usize];
            let answer = gpu::readback(target, [0, 0, width, height], &mut read, 4 * width, &mut [0; abi::record::SIZE]);
            if answer != 0 { return Some(format!("target {target} is lost: {answer}")); }
            let (mut first, mut count) = (None, 0);
            for (at, (got, want)) in read.chunks(4).zip(&mut image.pixels).enumerate() {
                let got = [2, 1, 0, 3].map(|c| i128::from(got[c]));
                let off = (0..4).map(|c| (got[c] - want[c]).abs()).max().unwrap_or(0);
                apart[off.min(3) as usize] += 1;
                if off > near {
                    first.get_or_insert((at as u32, got, *want));
                    count += 1;
                }
                *want = got;
            }
            if let Some((at, got, want)) = first.filter(|_| wrong.is_none() && count > (few * read.len() / 4).div_ceil(10_000)) {
                wrong = Some(format!("target {target} at {}, {}: {got:?}, and {want:?} here, with red first; {count} pixels of it differ, {} bytes are not 0",
                    at % width, at / width, read.iter().filter(|&&b| b != 0).count()));
            }
        }
        wrong
    }
}

fn number(name: &str, default: u64) -> u64 {
    std::env::var(name).ok().and_then(|v| v.parse().ok()).unwrap_or(default)
}

/// How strangers' streams are sent, and what is asked of the device.
pub struct Strangers {
    pub count: u64,
    pub seed: u64,
    /// After how many streams the pixels are compared. With 0 nothing is computed here, and only the answers count.
    pub group: u64,
    /// What a pixel may be off by, and how many of 10,000 may be off by more: in a small target too, one may.
    pub near: i128,
    pub few: usize,
    /// What the system's check says of a stream.
    pub check: fn(&[u32], &World) -> Result<(), stream::Refusal>,
}
/// Send them, and say what came of it. It panics where the device did something else. Breenix's suite calls this too.
pub fn strangers(Strangers { count, seed, group: size, near, few, check }: Strangers) -> String {
    let mut random = Random(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15));
    let mut world = World::new(&mut random);
    let (mut taken, mut compared, mut refusals, mut apart) = (0, 0, BTreeMap::new(), [0; 4]);
    let mut group = Vec::new();
    for n in 0..count {
        let mut words = world.stream(&mut random);
        if n % 3 != 0 {
            world.damage(&mut random, &mut words);
        }
        let checked = check(&words, &world);
        let (error, sent) = gpu::submit(world.context, &words);
        match checked {
            Ok(()) => {
                assert_eq!(error, 0, "stream {n} of seed {seed}: {sent:?} {words:?}");
                if size > 0 { world.paint(&words, &mut compared); }
                taken += 1;
            }
            Err(refusal) => {
                assert_eq!((sent.error_index, sent.error), (refusal.index, refusal.error), "stream {n} of seed {seed}: {words:?}");
                assert_eq!(error, if refusal.is_work_limit() { -errno::EDQUOT } else { -errno::EINVAL });
                *refusals.entry(refusal.error).or_insert(0) += 1;
            }
        }
        if size == 0 { continue; }
        group.push(words);
        if group.len() as u64 == size || n + 1 == count {
            if let Some(wrong) = world.differs(near, few, &mut apart) {
                panic!("one of the {size} streams up to {n} of seed {seed}: {wrong}\nread again: {:?}\n{group:?}", world.differs(0, 0, &mut [0; 4]));
            }
            group.clear();
        }
    }
    world.images.keys().chain(world.buffers.keys()).for_each(|&handle| { gpu::resource_destroy(handle); });
    gpu::context_destroy(world.context);
    // That many of each, so that the run says something.
    assert!(taken > count / 5 && taken < count * 9 / 10);
    format!("{count} streams from seed {seed}: {taken} drawn, with {compared} draws that libgfx-ref drew too; refused by error: {refusals:?}; pixels right, off by 1, by 2, and by more: {apart:?}")
}

/// One test at a time has the device.
#[cfg(test)]
static ALONE: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[test]
fn strangers_streams_do_what_their_words_say_or_nothing() {
    let _alone = ALONE.lock();
    let check = |words: &[u32], world: &World| {
        let plan = stream::walk(words, world, Blending::InOrder, &mut ())?;
        assert!(plan.work() <= limits::WORK);
        Ok(())
    };
    println!("{}", strangers(Strangers { count: number("STREAMS", 3_000), seed: number("SEED", 1), group: number("GROUP", 16), near: 0, few: 0, check }));
}

/// Paints of any size, as a page might ask for them: from 0.0001 to 10 million, and in groups up to 1,000 deep. What
/// `libgfx` sends to the device for them is computed here again, and every surface and layer has to be the same.
/// `PAINTS` is how many pictures, and `SEED` where to begin. It needs `--features watch`.
#[cfg(feature = "watch")]
mod paints {
    use super::*;
    use gpu::watch::{self, Sent};
    use libgfx::paint::{Area, Corners, Fill, Filter, Matrix, Rgba, Stop, Style};
    use libgfx::{blit::{Layout, Texture}, paint, surface};
    use surface::Surface;

    impl World {
        fn follow(&mut self, sent: Sent) {
            match sent {
                Sent::Image { handle, target, format, width, height } => {
                    let pixels = vec![if format == format::R8 { [0, 0, 0, 255] } else { [0; 4] }; (width * height) as usize];
                    self.images.insert(handle, Image { target, format, width: width as i32, height: height as i32, pixels });
                    if target { self.targets.push(handle); }
                }
                Sent::Buffer { handle, size } => { self.buffers.insert(handle, vec![0; size as usize / 4]); }
                Sent::Upload { resource, rect: [x, y, w, _], pixels, source } => {
                    if let Some(words) = self.buffers.get_mut(&resource) {
                        assert_eq!(x % 4 + w % 4, 0);
                        for (to, from) in words[x as usize / 4..].iter_mut().zip(pixels.chunks(4)) {
                            *to = u32::from_le_bytes(from.try_into().unwrap());
                        }
                        return;
                    }
                    let image = self.images.get_mut(&resource).expect("it was made");
                    let size = upload_source::bytes(source) as usize;
                    for (i, pixel) in pixels.chunks(size).enumerate() {
                        let (i, w) = (i as u32, w);
                        let to = ((y + i / w) * image.width as u32 + x + i % w) as usize;
                        image.pixels[to] = if image.format == format::R8 { [pixel[0].into(), 0, 0, 255] } else {
                            let [b, g, r, a] = upload_source::channels(source, pixel);
                            [r, g, b, a].map(i128::from)
                        };
                    }
                }
                Sent::Stream(words) => self.paint(&words, &mut 0),
                Sent::Gone(handle) => {
                    self.images.remove(&handle);
                    self.buffers.remove(&handle);
                    self.targets.retain(|t| *t != handle);
                }
            }
        }
    }

    struct Scene<'a> {
        random: &'a mut Random,
        pictures: &'a [Texture],
        /// How many draws it may still have, and the most memory that the device had.
        left: u32,
        most: u64,
    }
    impl Scene<'_> {
        fn chance(&mut self, of: u64) -> bool {
            self.random.next() % of == 0
        }
        fn size(&mut self) -> f32 {
            if self.chance(2) { return self.random.within(1, 4_000) as f32 / 64.0; }
            10f32.powf(self.random.within(-4_000, 7_000) as f32 / 1_000.0)
        }
        fn place(&mut self) -> f32 {
            if self.chance(8) { let far = self.size(); return if self.chance(2) { -far } else { far }; }
            self.random.within(-1_500, 4_500) as f32 / 64.0
        }
        fn area(&mut self) -> Area {
            let (w, h) = (self.size(), self.size());
            // Most of what is large has its middle here.
            let at = |s: &mut Self, size: f32| if size > 100.0 && !s.chance(4) { s.place() - size / 2.0 } else { s.place() };
            Area::new(at(self, w), at(self, h), w, h)
        }
        fn corners(&mut self) -> Corners {
            if self.chance(2) { Corners::SQUARE } else { Corners(core::array::from_fn(|_| [self.size(), self.size()])) }
        }
        fn color(&mut self) -> Rgba {
            let [b, g, r, a] = self.random.color().to_le_bytes();
            Rgba::new(r, g, b, if self.chance(2) { 255 } else { a })
        }
        fn style(&mut self) -> Style {
            Style { opacity: if self.chance(2) { 255 } else { self.random.color() as u8 }, blend: if self.chance(2) { blend::NORMAL } else { self.random.next() as u32 % blend::COUNT } }
        }
        fn matrix(&mut self) -> Matrix {
            match self.random.next() % 4 {
                0 => Matrix::rotate(self.random.within(0, 1_000) as f64 / 1_000.0),
                1 => { let by = f64::from(self.size()); Matrix::scale(by, by) }
                2 => Matrix::scale(f64::from(self.size()), f64::from(self.size())),
                _ => Matrix([0; 6].map(|_| f64::from(self.place()) / 16.0)),
            }
        }
        fn filters(&mut self) -> Vec<Filter> {
            (0..[0, 0, 1, 1, 2][self.random.next() as usize % 5]).map(|_| {
                let sigma = if self.chance(4) { self.size() } else { self.random.within(0, 400) as f32 / 64.0 };
                if self.chance(2) { Filter::Blur(sigma) } else { Filter::Shadow { x: self.place() / 8.0, y: self.place() / 8.0, sigma, color: self.color() } }
            }).collect()
        }
        fn fill(&mut self, s: &mut Surface) {
            let mut stops: Vec<Stop> = (0..self.random.within(1, 40)).map(|_| Stop { at: self.random.within(-4, 20) as f32 / 16.0, color: self.color() }).collect();
            if !self.chance(8) { stops.sort_by(|a, b| a.at.total_cmp(&b.at)); }
            let (stops, repeat) = (&stops[..], self.chance(3));
            let point = |s: &mut Self| [s.place(), s.place()];
            let pictures = self.pictures;
            let source = &pictures[self.random.next() as usize % pictures.len()];
            let fill = match self.random.next() % 6 {
                0 => Fill::Color(self.color()),
                1 => Fill::Linear { from: point(self), to: point(self), stops, repeat },
                2 => Fill::Radial { center: point(self), radii: [self.size(), self.size()], stops, repeat },
                3 => Fill::Conic { center: point(self), start: self.place(), stops, repeat },
                _ => {
                    let from = if self.chance(2) { Area::new(0.0, 0.0, 64.0, 64.0) } else { self.area() };
                    Fill::Picture { source, from, to: self.area(), smooth: !self.chance(3), repeat }
                }
            };
            let (area, corners, style) = (self.area(), self.corners(), self.style());
            if self.chance(4) { paint::ring(s, (area, corners), (self.area(), self.corners()), fill, style) } else { paint::fill_with(s, area, corners, fill, style) }
        }
        fn some(&mut self, s: &mut Surface, depth: u32) {
            self.most = self.most.max(gpu::counters().resource_bytes);
            for _ in 0..self.random.within(1, 4) {
                if self.left == 0 { return; }
                self.left -= 1;
                match self.random.next() % 12 {
                    0..=3 => self.fill(s),
                    4 => { let to = self.area(); paint::picture(s, &self.pictures[self.random.next() as usize % self.pictures.len()], to, self.style()) }
                    5 => { let hole = if self.chance(2) { Some((self.area(), self.corners())) } else { None }; paint::shadow(s, self.area(), self.corners(), self.size(), self.color(), hole) }
                    6 => paint::inner_shadow(s, self.area(), self.corners(), (self.area(), self.corners()), self.size(), self.color()),
                    7 => s.blur_behind(self.area(), self.corners(), self.size()),
                    8 if depth > 0 => { s.push_matrix(&self.matrix()); self.some(s, depth - 1); s.pop_matrix(); }
                    9 if depth > 0 => { s.push_round_clip(self.area(), self.corners()); self.some(s, depth - 1); s.pop_clip(); }
                    _ if depth > 0 => self.group(s, depth),
                    _ => self.fill(s),
                }
            }
        }
        fn group(&mut self, s: &mut Surface, depth: u32) {
            let bounds = if self.chance(3) { surface::Rect::new(self.random.within(-20, 40), self.random.within(-20, 40), self.random.within(0, 90), self.random.within(0, 90)) } else { surface::Rect::new(0, 0, 200, 200) };
            let (style, filters) = (self.style(), self.filters());
            s.group(bounds, style, &filters, |s| self.some(s, depth - 1));
        }
        /// One group in the other, to that depth, each with something of its own.
        fn nest(&mut self, s: &mut Surface, left: u32) {
            self.most = self.most.max(gpu::counters().resource_bytes);
            if self.chance(8) { self.fill(s); }
            if left > 0 {
                let style = Style { opacity: 250, blend: if self.chance(4) { self.random.next() as u32 % blend::COUNT } else { blend::NORMAL } };
                let filters = if self.chance(16) { self.filters() } else { Vec::new() };
                s.group(surface::Rect::new(0, 0, 200, 200), style, &filters, |s| self.nest(s, left - 1));
            }
        }
    }

    #[test]
    fn paints_of_any_size_and_depth_are_what_the_reference_makes_of_them() {
        let _alone = ALONE.lock();
        let (count, seed) = (number("PAINTS", 300), number("SEED", 1));
        watch::take();
        let mut world = World { context: 0, images: BTreeMap::new(), targets: vec![], colored: vec![], single: vec![], buffers: BTreeMap::new(), glyphs: vec![], holds: vec![] };
        let mut random = Random(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15));
        let pictures: Vec<Texture> = [(64, 64), (1, 1), (7, 40), (300, 3)].map(|(w, h)| {
            let mut bytes = random.bytes(4 * w * h);
            bytes.chunks_mut(4).for_each(|p| (0..3).for_each(|i| p[i] = p[i].min(p[3])));
            Texture::from_pixels(w, h, &bytes, 4 * w, Layout::Bgra).unwrap()
        }).into();
        let (mut most, mut streams, mut longest) = (0, 0, std::time::Duration::ZERO);
        let begin = gpu::counters().resource_bytes;
        for n in number("FIRST", 0)..number("FIRST", 0) + count {
            let mut random = Random((seed << 32 | n).wrapping_mul(0x9e37_79b9_7f4a_7c15));
            let (w, h) = (random.within(1, 80) as usize, random.within(1, 60) as usize);
            let mut surface = Surface::new(w, h, if n % 2 == 0 { surface::Format::BGRX } else { surface::Format::BGRA_PREMULTIPLIED }).unwrap();
            let mut scene = Scene { random: &mut random, pictures: &pictures, left: 24, most: 0 };
            let began = std::time::Instant::now();
            surface.batch(|s| if n % 10 == 9 { scene.nest(s, 1_000) } else { scene.some(s, 6) });
            assert_eq!(surface.error(), None, "picture {n} of seed {seed}");
            surface.wait().unwrap();
            longest = longest.max(began.elapsed());
            most = most.max(scene.most);
            for sent in watch::take() {
                streams += u64::from(matches!(sent, Sent::Stream(_)));
                world.follow(sent);
            }
            if let Some(wrong) = world.differs(0, 0, &mut [0; 4]) {
                panic!("picture {n} of seed {seed}, {w} x {h}: {wrong}");
            }
        }
        println!("{count} pictures from seed {seed} in {streams} streams are the same; the longest took {longest:?}, and the device had {} MiB more at most", (most - begin) >> 20);
        // Two sets of layers, of which one is still under way, and what is rounded up.
        assert!(most - begin <= 8 * surface::GROUP_PIXELS as u64 + (64 << 20));
    }
}
