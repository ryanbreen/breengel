//! How long the device takes for the streams that cost it most, each as large as the limits let it be:
//! `cargo test -p breengel-system --release --test costs -- --ignored --nocapture`. The prices in
//! `limits` come from it. Breenix's `suite-paints` measures its own devices with these too.

use std::time::{Duration, Instant};

use breengel_system::gpu::{self, abi};
use abi::{draw::{self, Instance}, errno, format, paint::{self, block as b, flags as f, source as s}, pipeline as p, stream::encode, upload_source};

#[derive(Clone, Copy)]
struct Made {
    side: u32,
    context: u64,
    large: [u64; 2],
    small: [u64; 2],
    texture: u64,
    picture: u64,
    glyph: u64,
}

/// The check of this system.
fn walk(words: &[u32], made: &Made) -> Result<abi::stream::Plan, abi::stream::Refusal> {
    #[cfg(target_os = "breenix")]
    return abi::stream::validate_paints(words, made);
    #[cfg(not(target_os = "breenix"))]
    abi::stream::walk(words, made, abi::stream::Blending::InOrder, &mut ())
}
fn number(name: &str, or: u32) -> u32 {
    std::env::var(name).ok().and_then(|v| v.parse().ok()).unwrap_or(or)
}

/// The crossings of a glyph of 1024 by 1 pixels: as many in its row as one pixel may have, which are also
/// its table's first sub-row.
const CROSSINGS: u32 = (abi::limits::PIXEL / 64) as u32 - 1;
fn crossing(i: u32) -> u32 {
    match i {
        0 => 0,
        1..=8 => CROSSINGS,
        _ if i % 2 == 1 => ((i / 128) as f32).to_bits(),
        _ if i % 4 == 2 => 1,
        _ => u32::MAX,
    }
}
const GLYPH: u32 = 4 * (9 + 2 * CROSSINGS);

fn make(side: u32) -> Made {
    let target = |side| gpu::target_create(format::B8G8R8A8, side, side).expect("a target");
    let made = Made {
        side,
        context: gpu::context_create_for(0).expect("a device"),
        large: [target(side), target(side)],
        small: [target(64), target(64)],
        texture: gpu::texture_create(format::B8G8R8A8, side, side).expect("a texture"),
        picture: gpu::texture_create(format::R8, 64, 64).expect("a texture"),
        glyph: gpu::buffer_create(GLYPH.into()).expect("a buffer"),
    };
    assert_eq!(gpu::upload(made.context, made.picture, [0, 0, 64, 64], &[255; 64 * 64], 64, upload_source::R8, 1).0, 0);
    let table: Vec<u8> = (0..GLYPH / 4).flat_map(|i| crossing(i).to_le_bytes()).collect();
    assert_eq!(gpu::upload(made.context, made.glyph, [0, 0, GLYPH, 1], &table, GLYPH, upload_source::R8, 2).0, 0);
    // Noise, because the device keeps a picture of one color in no memory. What nobody wrote is cleared
    // before its first use, which is not to be timed either.
    let mut seed = 1u32;
    let noise: Vec<u8> = (0..side as usize * side as usize * 4).map(|_| { seed = seed.wrapping_mul(1664525).wrapping_add(1013904223); (seed >> 24) as u8 }).collect();
    assert_eq!(gpu::upload(made.context, made.texture, [0, 0, side, side], &noise, side * 4, upload_source::B8G8R8A8, 1).0, 0);
    let mut words = Vec::new();
    for target in made.large.into_iter().chain(made.small) {
        encode::begin(&mut words, target);
        encode::clear(&mut words, 0xff10_2030);
    }
    encode::begin(&mut words, made.large[0]);
    encode::copy(&mut words, made.texture, [0, 0, side, side], made.large[0], [0, 0]);
    encode::copy(&mut words, made.texture, [0, 0, side, side], made.large[1], [0, 0]);
    let (error, sent) = gpu::submit(made.context, &words);
    assert_eq!(error, 0);
    assert_eq!(gpu::wait(made.context, sent.fence, u64::MAX).0, 0);
    made
}

/// Begin in `target`.
fn into(words: &mut [u32], target: u64) {
    (words[2], words[3]) = (target as u32, (target >> 32) as u32);
}
/// What was measured was drawn: some devices tell of a failure only to who reads.
fn drawn(made: &Made) {
    for target in made.large.into_iter().chain(made.small) {
        assert_eq!(gpu::readback(target, [0, 0, 1, 1], &mut [0; 4], 4, &mut [0; abi::record::SIZE]), 0, "a target was lost");
    }
}

/// The longest stream of `part` after `part` that is taken, up to `most` parts.
fn largest(made: &Made, most: usize, part: &dyn Fn(&mut Vec<u32>, usize)) -> (usize, Vec<u32>) {
    let words = |count: usize| {
        let mut words = Vec::new();
        (0..count).for_each(|i| part(&mut words, i));
        words
    };
    let (mut good, mut bad) = (0, most + 1);
    while good + 1 < bad {
        let middle = if bad == most + 1 && good == 0 { most } else { good + (bad - good) / 2 };
        match walk(&words(middle), made) {
            Ok(_) => good = middle,
            Err(_) => bad = middle,
        }
    }
    (good, words(good))
}

impl abi::stream::Resolver for Made {
    fn target(&self, handle: u64) -> Option<abi::stream::TargetInfo> {
        let side = if self.large.contains(&handle) { self.side } else if self.small.contains(&handle) { 64 } else { return None };
        Some(abi::stream::TargetInfo { width: side, height: side, invalid: false, format: format::B8G8R8A8 })
    }
    fn source(&self, handle: u64) -> Option<abi::stream::SourceInfo> {
        if handle == self.texture || handle == self.picture {
            let (side, format) = if handle == self.texture { (self.side, format::B8G8R8A8) } else { (64, format::R8) };
            return Some(abi::stream::SourceInfo { width: side, height: side, format, invalid: false });
        }
        self.target(handle).map(|t| abi::stream::SourceInfo { width: t.width, height: t.height, format: t.format, invalid: false })
    }
    fn buffer_size(&self, handle: u64) -> Option<u64> {
        (handle == self.glyph).then_some(GLYPH.into())
    }
    fn buffer_rect(&self, _: u64, _: u64) -> [i32; 4] {
        [0; 4]
    }
    fn buffer_word(&self, _: u64, offset: u64) -> u32 {
        crossing(offset as u32 / 4)
    }
}

#[test]
#[ignore = "a measurement, of several seconds"]
fn what_the_costliest_streams_take() {
    costliest(number("SIDE", 4096), std::env::var("ONLY").ok().as_deref());
}
/// Draw each of them, or those whose names have `wanted` in them, and return what the slowest took.
pub fn costliest(side: u32, wanted: Option<&str>) -> Duration {
    let made = make(side);
    let edge = side as i32;
    let (large, small) = (made.large, made.small);
    let one = |words: &mut Vec<u32>, pipe: u32, texture: u64, rect: [i32; 4], params: &[u32]| {
        let mut all = [0; 16];
        all[..params.len()].copy_from_slice(params);
        draw::encode(words, pipe, 0, texture, 0, 0, &[Instance { rect, params: all }]);
    };
    let dot = |i: usize| {
        let (x, y) = (i as i32 * 7 % 60, i as i32 / 60 * 3 % 60);
        [x, y, x + 1, y + 1]
    };
    let full = [0, 0, edge, edge];
    let mut parts: Vec<(&str, usize, Box<dyn Fn(&mut Vec<u32>, usize)>)> = vec![
        ("clears of a large target", 65_536, Box::new(move |w, i| { encode::begin(w, large[i % 2]); encode::clear(w, i as u32) })),
        ("whole rectangles of SOLID", 65_536, Box::new(move |w, i| { if i == 0 { encode::begin(w, large[0]) } encode::draw(w, p::SOLID, i as u32, &[full]) })),
        ("whole rectangles of COPY", 65_536, Box::new(move |w, i| { if i == 0 { encode::begin(w, large[0]) } encode::draw_sampled(w, p::COPY, made.texture, &[[0, 0, edge, edge, 0, 0]]) })),
        ("whole copies", 65_536, Box::new(move |w, i| encode::copy(w, large[i % 2], [0, 0, side, side], large[1 - i % 2], [0, 0]))),
        ("halves of OVER", 65_536, Box::new(move |w, i| { if i == 0 { encode::begin(w, large[0]) } one(w, p::OVER, made.texture, [0, 0, edge, edge / 2 - 1], &[]) })),
        ("dots in two large targets by turns", 65_536, Box::new(move |w, i| { encode::begin(w, large[i % 2]); encode::draw(w, p::SOLID, i as u32, &[dot(i)]) })),
        ("dots in two small targets by turns", 65_536, Box::new(move |w, i| { encode::begin(w, small[i % 2]); encode::draw(w, p::SOLID, i as u32, &[dot(i)]) })),
        ("dots and copies of a pixel by turns", 32_768, Box::new(move |w, i| {
            if i == 0 { encode::begin(w, small[0]) }
            encode::draw(w, p::SOLID, i as u32, &[dot(i)]);
            encode::copy(w, small[1], [1, 1, 1, 1], small[0], [2, 2]);
        })),
        ("copies of a pixel", 65_536, Box::new(move |w, i| encode::copy(w, small[1], [1, 1, 1, 1], small[0], [i as u32 % 60, 2]))),
        ("draws of a dot, two pipelines by turns", 65_536, Box::new(move |w, i| {
            if i == 0 { encode::begin(w, small[0]) }
            if i % 2 == 0 { encode::draw(w, p::SOLID, i as u32, &[dot(i)]) } else { one(w, p::CIRCLE_FILL, 0, dot(i), &[30, 30, 90]) }
        })),
        ("draws of a dot from two textures by turns", 65_536, Box::new(move |w, i| {
            if i == 0 { encode::begin(w, small[0]) }
            encode::draw_sampled(w, p::COPY, if i % 2 == 0 { made.texture } else { small[1] }, &[[1, 1, 2, 2, 0, 0]])
        })),
        ("a million dots", 1024, Box::new(move |w, i| {
            if i == 0 { encode::begin(w, small[0]) }
            encode::draw(w, p::SOLID, i as u32, &(0..1024).map(dot).collect::<Vec<_>>())
        })),
        ("a million empty rectangles", 1024, Box::new(move |w, i| {
            if i == 0 { encode::begin(w, small[0]) }
            encode::draw(w, p::SOLID, i as u32, &[[5, 5, 5, 5]; 1024])
        })),
        ("lines on one pixel", 1024, Box::new(move |w, i| {
            if i == 0 { encode::begin(w, small[0]) }
            draw::encode(w, p::LINE, i as u32, 0, 0, 0, &[Instance { rect: [5, 5, 6, 6], params: [0, 0, 63, 63, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0] }; 256])
        })),
        ("gradients on one pixel", 1024, Box::new(move |w, i| {
            if i == 0 { encode::begin(w, small[0]) }
            draw::encode(w, p::GRADIENT_V, i as u32, 0, 0, 0, &[Instance { rect: [5, 5, 6, 6], params: [0, 64, 9, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0] }; 256])
        })),
        ("triangles of a dot", 65_536, Box::new(move |w, i| {
            if i == 0 { encode::begin(w, small[0]) }
            let params = [0, 0, 900, 0, 0, 900, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
            draw::encode(w, p::TRIANGLE, i as u32, 0, 0, 0, &(0..16).map(|i| Instance { rect: dot(i), params }).collect::<Vec<_>>())
        })),
        ("rows of GRADIENT_V", 65_536, Box::new(move |w, i| { if i == 0 { encode::begin(w, large[0]) } one(w, p::GRADIENT_V, 0, [0, i as i32 % edge, edge, i as i32 % edge + 1], &[0, side, 9]) })),
        ("rows of NEAREST_SCALED", 65_536, Box::new(move |w, i| { if i == 0 { encode::begin(w, large[0]) } one(w, p::NEAREST_SCALED, made.texture, [0, i as i32 % edge, edge, i as i32 % edge + 1], &[0, 0, side, side, 0, 0, side, side]) })),
        ("pixels of BOX_FILTER over all of a texture", 65_536, Box::new(move |w, i| { if i == 0 { encode::begin(w, small[0]) } one(w, p::BOX_FILTER, made.texture, [0, 0, 1, 1], &[0, 0, 2, 2, 0, 0, side / 2 - 2, side / 2]) })),
        ("rows of BITMAP_TEXT", 65_536, Box::new(move |w, i| { if i == 0 { encode::begin(w, large[0]) } one(w, p::BITMAP_TEXT, made.picture, [0, i as i32 % edge, edge, i as i32 % edge + 1], &[0, 0, 0, 0, 64, 64, side / 64, 1]) })),
        ("pixels of COVERAGE_SPANS", 65_536, Box::new(move |w, i| {
            if i == 0 { encode::begin(w, small[0]) }
            let mut params = [0; 16];
            params[2..4].copy_from_slice(&[1024, 1]);
            draw::encode(w, p::COVERAGE_SPANS, 0, 0, made.glyph, GLYPH, &[Instance { rect: [i as i32, 0, i as i32 + 1, 1], params }]);
        })),
        ("draws of COVERAGE_SPANS on one pixel", 65_536, Box::new(move |w, i| {
            if i == 0 { encode::begin(w, small[0]) }
            let mut params = [0; 16];
            params[2..4].copy_from_slice(&[1024, 1]);
            draw::encode(w, p::COVERAGE_SPANS, 0, 0, made.glyph, GLYPH, &[Instance { rect: [5, 0, 6, 1], params }]);
        })),
        ("rows of COVERAGE_SPANS", 65_536, Box::new(move |w, i| {
            if i == 0 { encode::begin(w, large[0]) }
            let mut params = [0; 16];
            params[2..4].copy_from_slice(&[1024, 1]);
            draw::encode(w, p::COVERAGE_SPANS, 0, 0, made.glyph, GLYPH, &[Instance { rect: [0, 0, 256, 1], params }]);
        })),
        ("boxes of BOX_FILTER over all of a texture", 65_536, Box::new(move |w, i| { if i == 0 { encode::begin(w, small[0]) } one(w, p::BOX_FILTER, made.texture, [0, 0, 16, 16], &[0, 0, 16, 16, 0, 0, side, side]) })),
        ("commands BEGIN", 20 << 20, Box::new(move |w, i| encode::begin(w, small[i % 2]))),
    ];
    let color = |side: u32| block(side, &|_| {});
    parts.push(("paints that lie on each other", 65_536, Box::new(move |w, i| {
        if i == 0 { encode::begin(w, small[0]) }
        paint::encode(w, s::COLOR, 0, 0, &color(64), &[[0, 0, 60, 60 - i as i32 % 2]]);
    })));
    parts.push(("paints of a dot", 65_536, Box::new(move |w, i| {
        if i == 0 { encode::begin(w, small[0]) }
        paint::encode(w, s::COLOR, 0, 0, &color(64), &[dot(i)]);
    })));
    parts.push(("paints far apart", 65_536, Box::new(move |w, i| {
        if i == 0 { encode::begin(w, large[0]) }
        let [x, y, ..] = dot(i).map(|v| v * (edge / 64));
        paint::encode(w, s::COLOR, 0, 0, &color(side), &[[x, y, x + 1, y + 1]]);
    })));
    parts.push(("dots under 8 clips", 65_536, Box::new(move |w, i| {
        if i == 0 { encode::begin(w, small[0]); paint::encode_clips(w, &[shape(64, 20.0); 8]); }
        encode::draw(w, p::SOLID, i as u32, &[dot(i)]);
    })));
    parts.push(("changes of 8 clips", 65_536, Box::new(move |w, i| {
        if i == 0 { encode::begin(w, small[0]) }
        paint::encode_clips(w, &[shape(64, (i % 20) as f32); 8]);
        encode::draw(w, p::SOLID, i as u32, &[dot(i)]);
    })));
    for (name, source, flags, texture, block, clips) in paints(side, &made) {
        // Rows, so that the last of them fills what the limit leaves.
        parts.push((name, 65_536, Box::new(move |w, i| {
            if i == 0 { encode::begin(w, large[0]); if clips > 0 { paint::encode_clips(w, &vec![shape(side, 60.0); clips]); } }
            let y = i as i32 * 16 % edge;
            paint::encode(w, source, flags, texture, &block, &[[0, y, edge, y + 16]]);
        })));
    }
    let mut slowest = Duration::ZERO;
    for (what, most, part) in &parts {
        if wanted.is_some_and(|wanted| !what.contains(wanted)) {
            continue;
        }
        let (count, words) = largest(&made, number("MOST", *most as u32) as usize, part);
        let plan = walk(&words, &made).expect("it was taken");
        let mut times = Vec::new();
        for _ in 0..3 {
            let began = Instant::now();
            let (error, sent) = gpu::submit(made.context, &words);
            if error == -errno::ENOMEM { break; }
            let encoded = began.elapsed();
            let waited = if error == 0 { gpu::wait(made.context, sent.fence, u64::MAX).0 } else { error };
            times.push((began.elapsed(), encoded));
            if waited == -errno::ESTALE {
                panic!("{count} {what}: the device was lost after {:?}", began.elapsed());
            }
            assert_eq!(waited, 0, "{what}");
        }
        drawn(&made);
        if times.is_empty() {
            println!("{count:>8} {what}: there is no memory for so much");
            continue;
        }
        times.sort();
        let (all, encoded) = times[1];
        slowest = slowest.max(all);
        println!("{count:>8} {what}: {:.1} ms, {:.1} ms of it in the call; {:.1} MB, {plan:?}", all.as_secs_f64() * 1e3, encoded.as_secs_f64() * 1e3, words.len() as f64 * 4e-6);
    }
    println!("the slowest: {:.1} ms", slowest.as_secs_f64() * 1e3);
    gone(&made);
    slowest
}
/// Give everything back.
fn gone(made: &Made) {
    made.large.iter().chain(&made.small).chain(&[made.texture, made.picture, made.glyph]).for_each(|&handle| { gpu::resource_destroy(handle); });
    gpu::context_destroy(made.context);
}

/// What a pixel of each pipeline takes beside one of `SOLID`, over the whole of a target of `SIDE`: the prices of
/// `draw::steps` come from it. Each is drawn as often as makes the clock's own error small.
#[test]
#[ignore = "a measurement, of several seconds"]
fn what_a_pixel_of_each_pipeline_takes() {
    pipelines(number("SIDE", 4096));
}
pub fn pipelines(side: u32) {
    let made = make(side);
    let (edge, full) = (side as i32, [0, 0, side as i32, side as i32]);
    let one = |words: &mut Vec<u32>, pipe: u32, texture: u64, params: &[u32]| {
        let mut all = [0; 16];
        all[..params.len()].copy_from_slice(params);
        // In bands that one stream may ask for.
        let (_, rows) = largest(&made, side as usize, &|w, i| {
            if i == 0 { encode::begin(w, made.large[0]); draw::encode(w, pipe, 7, texture, 0, 0, &[Instance { rect: full, params: all }]); }
            w[HEAD + 3] = i as u32 + 1;
        });
        let rows = rows[HEAD + 3] as i32;
        for y in (0..edge).step_by(rows as usize) {
            encode::begin(words, made.large[0]);
            draw::encode(words, pipe, 7, texture, 0, 0, &[Instance { rect: [0, y, edge, (y + rows).min(edge)], params: all }]);
        }
        (4 + draw::HEADER + draw::INSTANCE, side as usize * rows as usize)
    };
    const HEAD: usize = 4 + draw::HEADER;
    let m = (-(1i32 << 20)) as u32;
    let list: [(&str, u32, u64, Vec<u32>); 16] = [
        ("COPY", p::COPY, made.texture, vec![]),
        ("COPY_SCALED by 2", p::COPY_SCALED, made.texture, vec![0, 0, 0, 0, 2]),
        ("NEAREST_SCALED", p::NEAREST_SCALED, made.texture, vec![0, 0, side, side, 0, 0, side / 2, side / 2]),
        ("BOX_FILTER of 1", p::BOX_FILTER, made.texture, vec![0, 0, side, side, 0, 0, side, side]),
        ("OVER", p::OVER, made.texture, vec![]),
        ("OVER_STRAIGHT", p::OVER_STRAIGHT, made.texture, vec![]),
        ("COVERAGE", p::COVERAGE, made.texture, vec![0, 0, 0, 0, 1]),
        ("BITMAP_TEXT", p::BITMAP_TEXT, made.picture, vec![0, 0, 0, 0, 64, 64, side / 64, 1]),
        ("LINE", p::LINE, 0, vec![0, 0, side - 1, side - 1]),
        ("CIRCLE_FILL", p::CIRCLE_FILL, 0, vec![0, 0, side * 2]),
        ("CIRCLE_OUTLINE", p::CIRCLE_OUTLINE, 0, vec![side / 2, side / 2, side * 2 / 3]),
        ("ROUNDED_RECT of small corners", p::ROUNDED_RECT, 0, vec![0, 0, side, side, 20]),
        ("ROUNDED_RECT of large corners", p::ROUNDED_RECT, 0, vec![0, 0, side, side, side / 2]),
        ("GRADIENT_V", p::GRADIENT_V, 0, vec![0, side, 0xff80_4020]),
        ("GRADIENT_V of a long way", p::GRADIENT_V, 0, vec![m, 1 << 30, 0xff80_4020]),
        ("TRIANGLE", p::TRIANGLE, 0, vec![m, m, 1 << 24, 0, 0, 1 << 24]),
    ];
    let time = |words: &[u32], step: usize| {
        let mut best = Duration::MAX;
        for _ in 0..5 {
            let began = Instant::now();
            let mut fence = 0;
            for turn in 0..TURNS {
                for part in words.chunks(step) {
                    // Each turn is a pass of its own: in one, the device leaves out what a later draw covers.
                    let mut part = part.to_vec();
                    into(&mut part, made.large[turn as usize % 2]);
                    let (error, sent) = gpu::submit(made.context, &part);
                    assert_eq!(error, 0, "{sent:?}");
                    fence = sent.fence;
                }
            }
            assert_eq!(gpu::wait(made.context, fence, u64::MAX).0, 0);
            best = best.min(began.elapsed());
        }
        drawn(&made);
        best.as_secs_f64() * 1e3 / f64::from(TURNS)
    };
    const TURNS: u32 = 16;
    let mut words = Vec::new();
    encode::begin(&mut words, made.large[0]);
    encode::draw(&mut words, p::SOLID, 7, &[full]);
    let solid = time(&words, words.len());
    let million = f64::from(side) * f64::from(side) / 1e6;
    println!("SOLID: {solid:.2} ms for all {million:.1} million pixels");
    for (name, pipe, texture, params) in &list {
        let mut words = Vec::new();
        let (step, band) = one(&mut words, *pipe, *texture, params);
        let ms = time(&words, step);
        println!("{name}: {ms:.2} ms, {:.1} of SOLID; priced {:?}, in {} streams", ms / solid, gpu::steps(*pipe).expect("known"), (side as usize * side as usize).div_ceil(band));
    }
    gone(&made);
}

fn shape(side: u32, radius: f32) -> [u32; b::SHAPE] {
    let mut v = [0.0f32; b::SHAPE];
    (v[0], v[4], v[8], v[9], v[18], v[19]) = (1.0, 1.0, side as f32, side as f32, 1.0, 1.0);
    v[10..18].fill(radius);
    v.map(f32::to_bits)
}
fn block(side: u32, edit: &dyn Fn(&mut Vec<u32>)) -> Vec<u32> {
    let mut v = vec![0; b::WORDS];
    v[..b::SHAPE].copy_from_slice(&shape(side, side as f32 / 100.0));
    v[b::OPACITY] = 255;
    v[b::COLOR] = 0x8040_2010;
    edit(&mut v);
    v
}
/// Paints over a whole target: their names, sources, flags, textures, blocks, and how many clips hold.
type Painted = (&'static str, u32, u32, u64, Vec<u32>, usize);
fn paints(side: u32, made: &Made) -> Vec<Painted> {
    let size = side as f32;
    let matrix = |v: &mut Vec<u32>, m: [f32; 6]| v[b::MATRIX..b::OPACITY].copy_from_slice(&m.map(f32::to_bits));
    let stops = |count: u32, m: [f32; 6]| block(side, &|v| {
        matrix(v, m);
        (v[b::COLOR], v[b::COUNT]) = (0, count);
        for i in 0..count {
            let apart = 1.0 / (count - 1) as f32;
            v.extend([(i as f32 * apart).to_bits(), if i == 0 { 0 } else { (1.0 / apart).to_bits() }, 0x8040_2010 + i]);
        }
    });
    let (k, half) = (1.0 / size, size / 2.0);
    let level = [k, 0.0, 0.0, 0.0, 0.0, 0.0];
    let round = [k, 0.0, -0.5, 0.0, k, -0.5];
    let sampled = |taps: u32, scale: f32| block(side, &|v| {
        matrix(v, [scale, 0.0, 0.0, 0.0, scale, 0.0]);
        v[b::COLOR] = 0;
        v[b::FROM..b::TAPS].copy_from_slice(&[0, 0, side, side]);
        v[b::TAPS] = taps;
    });
    let blur = |count: u32| block(side, &|v| {
        matrix(v, [1.0, 0.0, 0.0, 0.0, 1.0, 0.0]);
        v[b::COLOR] = 0;
        v[b::FROM..b::TAPS].copy_from_slice(&[0, 0, side, side]);
        v[b::COUNT] = count;
        let each = 65_536 / (2 * count);
        v.extend((0..count).map(|i| if i == 0 { 65_536 - 2 * each * (count - 1) } else { each }));
    });
    let shadow = |radius: f32| block(side, &|v| {
        matrix(v, [1.0, 0.0, -half, 0.0, 1.0, -half]);
        v[b::FROM..b::TAPS].copy_from_slice(&[half * 0.8, half * 0.8, radius, 0.01].map(f32::to_bits));
    });
    let plain = || block(side, &|_| {});
    vec![
        ("a color", s::COLOR, 0, 0, plain(), 0),
        ("a color, multiplied", s::COLOR, paint::blend::MULTIPLY, 0, plain(), 0),
        ("a color, by its luminosity", s::COLOR, 15, 0, plain(), 0),
        ("a color under 1 clip", s::COLOR, 0, 0, plain(), 1),
        ("a color under 8 clips", s::COLOR, 0, 0, plain(), 8),
        ("linear of 2 stops", s::LINEAR, 0, 0, stops(2, level), 0),
        ("linear of 8 stops", s::LINEAR, 0, 0, stops(8, level), 0),
        ("linear of 64 stops", s::LINEAR, 0, 0, stops(64, level), 0),
        ("radial of 2 stops", s::RADIAL, 0, 0, stops(2, round), 0),
        ("conic of 2 stops", s::CONIC, 0, 0, stops(2, round), 0),
        ("conic of 64 stops", s::CONIC, 0, 0, stops(64, round), 0),
        ("a picture, pixel for pixel", s::PICTURE, f::NEAREST, made.texture, sampled(1, 1.0), 0),
        ("a picture, larger", s::PICTURE, 0, made.texture, sampled(1, 0.3), 0),
        ("a picture of 2 x 2 taps", s::PICTURE, 0, made.texture, sampled(2, 1.0), 0),
        ("a picture of 8 x 8 taps", s::PICTURE, 0, made.texture, sampled(8, 1.0), 0),
        ("a shadow of a box", s::SHADOW, 0, 0, shadow(0.0), 0),
        ("a shadow of round corners", s::SHADOW, 0, 0, shadow(100.0), 0),
        ("a blur of 2 weights", s::BLUR, 0, made.texture, blur(2), 0),
        ("a blur of 13 weights", s::BLUR, 0, made.texture, blur(13), 0),
        ("a blur of 33 weights, down", s::BLUR, f::DOWN, made.texture, blur(33), 0),
    ]
}

/// The same for `PAINT`, by its sources, and with a blend mode and with clips: the prices of `paint::steps`.
#[test]
#[ignore = "a measurement, of several seconds"]
fn what_a_pixel_of_each_paint_takes() {
    painted(number("SIDE", 4096));
}
pub fn painted(side: u32) {
    let made = make(side);
    const TURNS: u32 = 8;
    let time = |parts: &[Vec<u32>]| {
        let mut best = Duration::MAX;
        for _ in 0..5 {
            let began = Instant::now();
            let mut fence = 0;
            for turn in 0..TURNS {
                for part in parts {
                    let mut part = part.clone();
                    into(&mut part, made.large[turn as usize % 2]);
                    let (error, sent) = gpu::submit(made.context, &part);
                    assert_eq!(error, 0, "{sent:?}");
                    fence = sent.fence;
                }
            }
            assert_eq!(gpu::wait(made.context, fence, u64::MAX).0, 0);
            best = best.min(began.elapsed());
        }
        drawn(&made);
        best.as_secs_f64() * 1e3 / f64::from(TURNS)
    };
    let edge = side as i32;
    let mut words = Vec::new();
    encode::begin(&mut words, made.large[0]);
    encode::draw(&mut words, p::SOLID, 7, &[[0, 0, edge, edge]]);
    let solid = time(&[words]);
    println!("SOLID: {solid:.2} ms");
    for (name, source, flags, texture, block, clips) in &paints(side, &made) {
        let price = paint::steps(*source, *flags, block) + paint::CLIP_STEPS * *clips as u64;
        // The box of the rectangles counts once more.
        let rows = ((abi::limits::WORK - (1 << 21)) / (u64::from(side) * (price + 1))).min(side.into()) as usize;
        let parts: Vec<Vec<u32>> = (0..edge).step_by(rows).map(|y| {
            let mut words = Vec::new();
            encode::begin(&mut words, made.large[0]);
            if *clips > 0 { paint::encode_clips(&mut words, &vec![shape(side, 60.0); *clips]); }
            paint::encode(&mut words, *source, *flags, *texture, block, &[[0, y, edge, (y + rows as i32).min(edge)]]);
            words
        }).collect();
        let ms = time(&parts);
        println!("{name}: {ms:.2} ms, {:.1} of SOLID; priced {price}, in {} streams", ms / solid, parts.len());
    }
    gone(&made);
}

/// What a context pays once: the first draw of each kind in it, and the second beside it.
#[test]
#[ignore = "a measurement"]
fn what_the_first_draws_take() {
    first();
}
pub fn first() {
    const SIDE: u32 = 512;
    for round in 1..=3 {
        let made = make(SIDE);
        let edge = SIDE as i32;
        let over = |pipe: u32, texture: u64| {
            let mut words = Vec::new();
            draw::encode(&mut words, pipe, 0x8040_2010, texture, 0, 0, &[Instance { rect: [0, 0, 64, 64], params: [0; 16] }]);
            words
        };
        let mut all = vec![("SOLID_OVER", over(p::SOLID_OVER, 0)), ("COVERAGE_OVER", over(p::COVERAGE_OVER, made.picture))];
        for (name, source, flags, texture, block, clips) in paints(SIDE, &made) {
            let mut words = Vec::new();
            if clips > 0 { paint::encode_clips(&mut words, &vec![shape(SIDE, 6.0); clips]); }
            paint::encode(&mut words, source, flags, texture, &block, &[[0, 0, edge, edge]]);
            all.push((name, words));
        }
        for (name, part) in all {
            let mut words = Vec::new();
            encode::begin(&mut words, made.large[0]);
            words.extend(part);
            let [first, second] = [0, 1].map(|_| {
                let began = Instant::now();
                let (error, sent) = gpu::submit(made.context, &words);
                assert_eq!(error, 0, "{sent:?}");
                assert_eq!(gpu::wait(made.context, sent.fence, u64::MAX).0, 0);
                began.elapsed().as_secs_f64() * 1e3
            });
            println!("context {round}, {name}: {first:.2} ms, and then {second:.2} ms");
        }
        drawn(&made);
        gone(&made);
    }
}
