//! How a stream becomes command buffers: across pieces of shared memory, in parts, and with uploads
//! between.

use breengel_system::gpu::{self, abi};
use abi::{draw::{self, Instance}, format, limits, pipeline as p, stream::encode, upload_source};

fn target(width: u32, height: u32) -> u64 {
    gpu::target_create(format::B8G8R8A8, width, height).expect("a target")
}
fn submit(context: u64, words: &[u32]) {
    let (error, sent) = gpu::submit(context, words);
    assert_eq!(error, 0, "{sent:?}");
}
fn read(target: u64, width: u32, height: u32) -> Vec<u32> {
    let mut bytes = vec![0; (width * height * 4) as usize];
    assert_eq!(gpu::readback(target, [0, 0, width, height], &mut bytes, width * 4, &mut [0; abi::record::SIZE]), 0);
    bytes.chunks(4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect()
}

/// A triangle's edges are read from the memory that its rectangle is in, wherever a piece of that ends.
#[test]
fn a_triangle_finds_its_edges_at_the_end_of_a_piece() {
    let context = gpu::context_create_for(0).expect("a device");
    for before in [16 * 1024 - 3, 16 * 1024 - 2, 16 * 1024 - 1, 16 * 1024] {
        let made = target(32, 32);
        let mut words = Vec::new();
        encode::begin(&mut words, made);
        encode::clear(&mut words, 0xff00_0000);
        // What another triangle would leave where the edges of this one are not.
        encode::draw(&mut words, p::SOLID, 0xff00_00ff, &vec![[0, 0, 1, 1]; before]);
        let mut params = [0; 16];
        params[..6].copy_from_slice(&[0, 0, 32, 0, 0, 32]);
        draw::encode(&mut words, p::TRIANGLE, 0xffff_ffff, 0, 0, 0, &[Instance { rect: [0, 0, 32, 32], params }; 2]);
        submit(context, &words);
        let pixels = read(made, 32, 32);
        for (i, pixel) in pixels.iter().enumerate() {
            let (x, y) = (i % 32, i / 32);
            // The longest side runs through the centers of the pixels where x + y is 31, and leaves them out.
            assert_eq!(*pixel, if x + y < 31 { 0xffff_ffff } else { 0xff00_0000 }, "after {before} rectangles at {x}, {y}");
        }
        gpu::resource_destroy(made);
    }
}

/// A stream that is more than one command buffer draws the same as in many streams.
#[test]
fn a_long_stream_is_drawn_in_parts() {
    let context = gpu::context_create_for(0).expect("a device");
    let (a, b) = (target(64, 64), target(64, 64));
    let mut words = Vec::new();
    let mut model = [vec![0u32; 64 * 64], vec![0u32; 64 * 64]];
    // 3,900 changes of target are work for three command buffers.
    for i in 0..3900u32 {
        let side = i as usize % 2;
        encode::begin(&mut words, [a, b][side]);
        let (x, y, color) = (i * 7 % 64, i * 31 % 64, 0xff00_0000 | i * 4099);
        encode::draw(&mut words, p::SOLID, color, &[[x as i32, y as i32, x as i32 + 1, y as i32 + 1]]);
        model[side][(y * 64 + x) as usize] = color;
    }
    for _ in 0..3 {
        submit(context, &words);
    }
    assert!(read(a, 64, 64) == model[0] && read(b, 64, 64) == model[1]);

    // As many rectangles as a stream may have, which are written before any of them is drawn.
    let mut words = Vec::new();
    encode::begin(&mut words, a);
    let rects: Vec<_> = (0..limits::INSTANCES as i32 - 1).map(|i| [i % 64, i / 64 % 64, i % 64 + 1, i / 64 % 64 + 1]).collect();
    encode::draw(&mut words, p::SOLID, 0xff11_2233, &rects);
    encode::draw(&mut words, p::SOLID, 0xff44_5566, &rects[..1]);
    submit(context, &words);
    let pixels = read(a, 64, 64);
    assert_eq!(pixels[0], 0xff44_5566);
    assert!(pixels[1..].iter().all(|&p| p == 0xff11_2233));
}

/// What is uploaded goes to the device also while nothing is drawn, and so does what is let go of.
#[test]
fn uploads_and_what_was_let_go_of_do_not_pile_up() {
    const SIDE: u32 = 2048;
    let context = gpu::context_create_for(0).expect("a device");
    let bytes = vec![7; (SIDE * SIDE * 4) as usize];
    let held = |what: &str| {
        let held = gpu::about().1;
        // Four command buffers of 64 MiB with as much again in textures, where the loops make 1.6 GB.
        assert!(held < 700 << 20, "{what}: {held} bytes");
    };
    for _ in 0..50 {
        let texture = gpu::texture_create(format::B8G8R8A8, SIDE, SIDE).expect("a texture");
        assert_eq!(gpu::upload(context, texture, [0, 0, SIDE, SIDE], &bytes, SIDE * 4, upload_source::B8G8R8A8, 1).0, 0);
        gpu::resource_destroy(texture);
        held("pictures");
    }
    // A buffer that is written again while the device may read it is another piece of memory.
    let size = 8 << 20;
    let (buffer, made) = (gpu::buffer_create(size).expect("a buffer"), target(8, 8));
    let mut params = [0; 16];
    params[2..4].copy_from_slice(&[8, 8]);
    let mut words = Vec::new();
    encode::begin(&mut words, made);
    draw::encode(&mut words, p::COVERAGE_SPANS, 0xffff_ffff, 0, buffer, 65 * 4, &[Instance { rect: [0, 0, 8, 8], params }]);
    for _ in 0..200 {
        let zeros = vec![0; size as usize];
        assert_eq!(gpu::upload(context, buffer, [0, 0, size as u32, 1], &zeros, size as u32, upload_source::R8, 1).0, 0);
        submit(context, &words);
        held("buffers");
    }
    for _ in 0..50 {
        let large = target(SIDE, SIDE);
        let mut words = Vec::new();
        encode::begin(&mut words, large);
        encode::draw(&mut words, p::SOLID, 1, &[[0, 0, 1, 1]]);
        submit(context, &words);
        gpu::resource_destroy(large);
        held("targets");
    }
}

/// A refusal is for its stream alone.
#[test]
fn a_refused_stream_leaves_everything_as_it_was() {
    let context = gpu::context_create_for(0).expect("a device");
    let (made, texture) = (target(16, 16), gpu::texture_create(format::B8G8R8A8, 4, 4).expect("a texture"));
    let mut good = Vec::new();
    encode::begin(&mut good, made);
    encode::clear(&mut good, 0xff01_0203);
    submit(context, &good);
    for round in 0..3 {
        // Good until its last instance, after more than a piece of memory.
        let mut bad = Vec::new();
        encode::begin(&mut bad, made);
        encode::clear(&mut bad, 0xffff_ffff);
        encode::draw(&mut bad, p::SOLID, 0xffff_ffff, &vec![[0, 0, 16, 16]; 20_000]);
        encode::draw_sampled(&mut bad, p::COPY, texture, &[[0, 0, 5, 4, 0, 0]]);
        let (error, sent) = gpu::submit(context, &bad);
        assert_eq!((error, sent.error, sent.error_index), (-abi::errno::EINVAL, abi::stream::error::SOURCE_RECT, 3));
        let mut words = Vec::new();
        encode::begin(&mut words, made);
        encode::draw(&mut words, p::SOLID, round, &[[round as i32, 0, round as i32 + 1, 1]]);
        submit(context, &words);
        let pixels = read(made, 16, 16);
        assert!((0..=round).all(|x| pixels[x as usize] == x) && pixels[round as usize + 1..].iter().all(|&p| p == 0xff01_0203));
    }
}
