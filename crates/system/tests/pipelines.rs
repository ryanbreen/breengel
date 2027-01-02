//! Every pipeline of the catalog, drawn by the device and computed here from its definition in
//! docs/stream.md with numbers that cannot run over: the pixels must be the same.

use breengel_system::gpu::{self, abi};
use abi::{draw::{self, Instance}, format, pipeline as p, stream::encode, upload_source};

mod model;
use model::{footprint, model, spans, split, Picture, Pixel, Random};

const W: i128 = 96;
const H: i128 = 64;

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
        let picture = |one: bool, random: &mut Random| {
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
                p::SOLID | p::SOLID_OVER => {}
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
                p::OVER | p::OVER_STRAIGHT | p::COVERAGE_OVER => a[2..4].copy_from_slice(&[2, 5]),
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
            let (texture, source) = match pipe {
                p::BITMAP_TEXT => &single,
                p::COVERAGE if a[4] == 0 => &single,
                p::COVERAGE_OVER if round / p::COUNT % 2 == 0 => &single,
                _ => &colored,
            };
            let rect = footprint(pipe, &a, rect, source.width as i64, source.height as i64);
            let mut words = Vec::new();
            encode::begin(&mut words, target);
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
                for (i, (got, want)) in read.chunks(4).zip(&pixels).enumerate() {
                    // Blue first, whatever order the target has.
                    let got = [2, 1, 0, 3].map(|c| i128::from(got[c]));
                    assert_eq!(got, *want, "round {round}, pipeline {pipe} {a:?} color {color:#x} in {rect:?}, at {}, {}", i as i128 % W, i as i128 / W);
                }
            }
            if buffer != 0 {
                gpu::resource_destroy(buffer);
            }
        }
    }
}
