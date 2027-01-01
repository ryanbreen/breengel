//! How long the device takes for the streams that cost it most, each as large as the limits let it be:
//! `cargo test -p breengel-system --release --test costs -- --ignored --nocapture`. The prices in
//! `limits` come from it.

use std::time::{Duration, Instant};

use breengel_system::gpu::{self, abi};
use abi::{draw::{self, Instance}, errno, format, pipeline as p, stream::encode, upload_source};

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

/// The crossings of a glyph of 1024 by 1 pixels: as many in its row as one pixel may have, which are also
/// its table's first sub-row.
const CROSSINGS: u32 = 65_535;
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
        match abi::stream::walk(&words(middle)[..], made, abi::stream::Blending::InOrder, &mut ()) {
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
    let side = std::env::var("SIDE").ok().and_then(|v| v.parse().ok()).unwrap_or(4096);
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
    let parts: Vec<(&str, usize, Box<dyn Fn(&mut Vec<u32>, usize)>)> = vec![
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
        ("commands BEGIN", 20 << 20, Box::new(move |w, i| encode::begin(w, small[i % 2]))),
    ];
    let wanted = std::env::var("ONLY").ok();
    let mut slowest = Duration::ZERO;
    for (what, most, part) in &parts {
        if wanted.as_deref().is_some_and(|wanted| !what.contains(wanted)) {
            continue;
        }
        let (count, words) = largest(&made, std::env::var("MOST").ok().and_then(|v| v.parse().ok()).unwrap_or(*most), part);
        let plan = abi::stream::walk(&words[..], &made, abi::stream::Blending::InOrder, &mut ()).expect("it was taken");
        let mut times = Vec::new();
        for _ in 0..3 {
            let began = Instant::now();
            let (error, sent) = gpu::submit(made.context, &words);
            let encoded = began.elapsed();
            let (waited, _) = if error == 0 { gpu::wait(made.context, sent.fence, u64::MAX) } else { (error, Default::default()) };
            times.push((began.elapsed(), encoded));
            if waited == -errno::ESTALE {
                panic!("{count} {what}: the device was lost after {:?}", began.elapsed());
            }
            assert_eq!(waited, 0, "{what}");
        }
        times.sort();
        let (all, encoded) = times[1];
        slowest = slowest.max(all);
        println!("{count:>8} {what}: {:.1} ms, {:.1} ms of it in the call; {:.1} MB, {plan:?}", all.as_secs_f64() * 1e3, encoded.as_secs_f64() * 1e3, words.len() as f64 * 4e-6);
    }
    println!("the slowest: {:.1} ms", slowest.as_secs_f64() * 1e3);
}
