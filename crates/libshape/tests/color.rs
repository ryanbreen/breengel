//! Glyphs with colors of their own, from tables that are made here: DejaVu Sans with `COLR` and `CPAL`, with `sbix`, and with
//! `CBLC` and `CBDT`. Then the same tables, damaged.

use libfont::color::{mode, Act, Colored, Extend, Paint, Stop};
use libfont::path::{Outlines, Path};
use libshape::Face;

const INK: [u8; 4] = [1, 2, 3, 255];
const SAME: [f32; 6] = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0];

/// Bytes of a table, whose links are filled in later.
#[derive(Default)]
struct Out(Vec<u8>);
impl Out {
    fn u8(&mut self, v: u8) -> &mut Self { self.0.push(v); self }
    fn u16(&mut self, v: u16) -> &mut Self { self.0.extend(v.to_be_bytes()); self }
    fn i16(&mut self, v: i16) -> &mut Self { self.0.extend(v.to_be_bytes()); self }
    fn u24(&mut self, v: u32) -> &mut Self { self.0.extend(&v.to_be_bytes()[1..]); self }
    fn u32(&mut self, v: u32) -> &mut Self { self.0.extend(v.to_be_bytes()); self }
    fn part(&mut self, v: f32) -> &mut Self { self.i16((v * 16384.0) as i16) }
    fn fixed(&mut self, v: f32) -> &mut Self { self.u32((v * 65536.0) as i32 as u32) }
    fn add(&mut self, other: &[u8]) -> &mut Self { self.0.extend(other); self }
}
fn bytes(f: impl FnOnce(&mut Out)) -> Vec<u8> { let mut o = Out::default(); f(&mut o); o.0 }

fn solid(entry: u16, alpha: f32) -> Vec<u8> { bytes(|o| { o.u8(2).u16(entry).part(alpha); }) }
fn line(extend: u8) -> Vec<u8> { bytes(|o| { o.u8(extend).u16(2).part(1.0).u16(1).part(1.0).part(0.0).u16(0).part(0.5); }) }
fn glyph(of: u16, under: &[u8]) -> Vec<u8> { bytes(|o| { o.u8(10).u24(6).u16(of).add(under); }) }
/// A table of one child whose numbers are `numbers`.
fn moved(format: u8, numbers: &[i16], under: &[u8]) -> Vec<u8> {
    bytes(|o| { o.u8(format).u24(4 + 2 * numbers.len() as u32); for &n in numbers { o.i16(n); } o.add(under); })
}
fn both(source: &[u8], mode: u8, back: &[u8]) -> Vec<u8> {
    bytes(|o| { o.u8(32).u24(8).u8(mode).u24(8 + source.len() as u32).add(source).add(back); })
}

fn with(tables: &[(&[u8; 4], Vec<u8>)]) -> Vec<u8> {
    let font = include_bytes!("../../../fonts/DejaVuSans.ttf");
    let count = usize::from(u16::from_be_bytes([font[4], font[5]]));
    let more = 16 * tables.len() as u32;
    let (mut head, mut rest) = (font[..12].to_vec(), font[12 + count * 16..].to_vec());
    head[4..6].copy_from_slice(&((count + tables.len()) as u16).to_be_bytes());
    for r in font[12..12 + count * 16].chunks(16) {
        head.extend(&r[..8]);
        head.extend((u32::from_be_bytes(r[8..12].try_into().unwrap()) + more).to_be_bytes());
        head.extend(&r[12..]);
    }
    for (tag, data) in tables {
        head.extend(*tag);
        head.extend([0; 4]);
        head.extend((font.len() as u32 + more + (rest.len() - (font.len() - 12 - count * 16)) as u32).to_be_bytes());
        head.extend((data.len() as u32).to_be_bytes());
        rest.extend(data);
    }
    head.extend(rest);
    head
}

/// The palette's two palettes, and a graph for each of glyphs 36 and on, with layers for glyph 90.
fn colors(graphs: &[Vec<u8>], layers: &[Vec<u8>]) -> Vec<(&'static [u8; 4], Vec<u8>)> {
    let cpal = bytes(|o| { o.u16(0).u16(2).u16(2).u16(4).u32(16).u16(0).u16(2); for c in [[10, 20, 30, 255], [40, 50, 60, 200], [70, 80, 90, 255], [1, 1, 1, 255]] { o.add(&c); } });
    let list = |paints: &[Vec<u8>], first: usize, record: usize, each: &dyn Fn(&mut Out, usize, u32)| bytes(|o| {
        o.u32(paints.len() as u32);
        let mut at = first + record * paints.len();
        for (i, p) in paints.iter().enumerate() { each(o, i, at as u32); at += p.len(); }
        for p in paints { o.add(p); }
    });
    let bases = list(graphs, 4, 6, &|o, i, at| { o.u16(36 + i as u16).u32(at); });
    let parts = list(layers, 4, 4, &|o, _, at| { o.u32(at); });
    let colr = bytes(|o| {
        o.u16(1).u16(1).u32(34).u32(40).u16(2).u32(48).u32(48 + bases.len() as u32).u32(48 + (bases.len() + parts.len()) as u32).u32(0).u32(0);
        o.u16(90).u16(0).u16(2).u16(40).u16(1).u16(41).u16(0xffff).add(&bases).add(&parts);
        // A box for the first graph alone.
        o.u8(1).u32(1).u16(36).u16(36).u24(12).u8(1).i16(-5).i16(-6).i16(700).i16(800);
    });
    vec![(b"CPAL", cpal), (b"COLR", colr)]
}

fn graphs() -> (Vec<Vec<u8>>, Vec<Vec<u8>>) {
    let linear = bytes(|o| { o.u8(4).u24(16); for v in [0, 0, 100, 0, 50, 50] { o.i16(v); } o.add(&line(1)); });
    let radial = bytes(|o| { o.u8(6).u24(16); for v in [1, 2, 3, 4, 5, 6] { o.i16(v); } o.add(&line(2)); });
    let sweep = bytes(|o| { o.u8(8).u24(12).i16(7).i16(8).part(-1.0).part(0.0).add(&line(0)); });
    let affine = bytes(|o| { o.u8(12).u24(7).u24(12).add(&solid(0, 1.0)).fixed(1.0).fixed(2.0).fixed(3.0).fixed(4.0).fixed(5.0).fixed(6.0); });
    (
        vec![
            glyph(40, &solid(0, 0.5)),
            glyph(40, &moved(14, &[10, 20], &moved(16, &[8192, 16384], &linear))),
            moved(24, &[8192], &glyph(40, &radial)),
            glyph(40, &sweep),
            glyph(40, &affine),
            bytes(|o| { o.u8(1).u8(2).u32(0); }),
            both(&glyph(40, &solid(0, 1.0)), 5, &glyph(41, &solid(1, 1.0))),
            both(&glyph(40, &solid(0, 1.0)), 23, &glyph(41, &solid(1, 1.0))),
            glyph(40, &glyph(41, &solid(0, 1.0))),
            moved(28, &[4096, 0], &glyph(40, &solid(0xffff, 1.0))),
            // One that goes round.
            bytes(|o| { o.u8(11).u16(46); }),
            moved(18, &[8192, 8192, 100, 200], &glyph(40, &solid(0, 1.0))),
        ],
        vec![glyph(40, &solid(0, 1.0)), bytes(|o| { o.u8(11).u16(36); })],
    )
}

#[test]
fn a_graph_of_paint_becomes_steps() {
    let (graphs, layers) = graphs();
    let face = Face::parse(with(&colors(&graphs, &layers)), 0).unwrap();
    let path = |g: u32, m: [f32; 6]| { let mut p = Path::new(); face.outline(g, &mut p).unwrap(); p.transform(&m); p };
    let acts = |g: u32| match face.color(g, 20.0, INK) { Some(Colored::Acts(a, _)) => a, other => panic!("{g}: {other:?}") };
    let fill = |g: u32, paint: Paint, matrix: [f32; 6]| Act::Fill { path: Some(path(g, SAME)), paint, matrix };
    let (half, whole) = ([30, 20, 10, 128], [30, 20, 10, 255]);
    let blue = [60, 50, 40, 200];
    let stops = || vec![Stop { at: 0.0, color: half }, Stop { at: 1.0, color: blue }];
    assert!(face.has_colors() && face.palettes() == 2);
    assert_eq!(face.color(35, 20.0, INK), None);
    assert_eq!(face.color(36, 20.0, INK), Some(Colored::Acts(vec![fill(40, Paint::Color(half), SAME)], [-5.0, -6.0, 700.0, 800.0])));
    // The line from (0, 0) to (100, 0) changes along the direction at a right angle to that to (50, 50).
    assert_eq!(acts(37), [fill(40, Paint::Linear { from: [0.0, 0.0], to: [50.0, -50.0], stops: stops(), extend: Extend::Repeat }, [0.5, 0.0, 10.0, 0.0, 1.0, 20.0])]);
    let Act::Fill { path: Some(turned), paint, matrix } = &acts(38)[0] else { panic!() };
    assert_eq!(*paint, Paint::Radial { from: ([1.0, 2.0], 3.0), to: ([4.0, 5.0], 6.0), stops: stops(), extend: Extend::Reflect });
    // A quarter of a turn against the clock.
    assert!(matrix.iter().zip([0.0, -1.0, 0.0, 1.0, 0.0, 0.0]).all(|(a, b)| (a - b).abs() < 1e-6), "{matrix:?}");
    assert_eq!(turned.steps.len(), path(40, SAME).steps.len());
    assert_eq!(acts(39), [fill(40, Paint::Sweep { center: [7.0, 8.0], stops: vec![Stop { at: 0.0, color: half }, Stop { at: 0.5, color: blue }], extend: Extend::Pad }, SAME)]);
    assert_eq!(acts(40), [fill(40, Paint::Color(whole), [1.0, 3.0, 5.0, 2.0, 4.0, 6.0])]);
    assert_eq!(acts(41), [fill(40, Paint::Color(whole), SAME), fill(40, Paint::Color(half), SAME)]);
    let (a, b) = (fill(40, Paint::Color(whole), SAME), fill(41, Paint::Color(blue), SAME));
    assert_eq!(acts(42), [Act::Begin, a.clone(), Act::Begin, b.clone(), Act::End(mode::KEEP), Act::End(mode::OVER)]);
    assert_eq!(acts(43), [Act::Begin, b, Act::Begin, a, Act::End(1), Act::End(mode::OVER)]);
    assert_eq!(acts(44), [Act::Begin, fill(41, Paint::Color(whole), SAME), Act::Keep(path(40, SAME)), Act::End(mode::OVER)]);
    let Act::Fill { paint, matrix, .. } = &acts(45)[0] else { panic!() };
    assert_eq!(*paint, Paint::Color(INK));
    assert!((matrix[1] + 1.0).abs() < 1e-6 && matrix[3] == 0.0, "{matrix:?}");
    assert_eq!(acts(46), []);
    // Half as large round (100, 200).
    assert_eq!(acts(47), [Act::Fill { path: Some(path(40, [0.5, 0.0, 50.0, 0.0, 0.5, 100.0])), paint: Paint::Color(whole), matrix: [0.5, 0.0, 50.0, 0.0, 0.5, 100.0] }]);
    // Layers of the older kind, and another palette.
    assert_eq!(acts(90), [fill(40, Paint::Color(blue), SAME), fill(41, Paint::Color(INK), SAME)]);
    let Some(Colored::Acts(other, _)) = face.with_palette(1).color(90, 20.0, INK) else { panic!() };
    assert_eq!(other[0], fill(40, Paint::Color([1, 1, 1, 255]), SAME));
}

fn pictures() -> Vec<(&'static [u8; 4], Vec<u8>)> {
    let glyphs = 6253usize;
    let strike = |ppem: u16| bytes(|o| {
        o.u16(ppem).u16(72);
        let first = 4 + 4 * (glyphs as u32 + 1);
        for g in 0..=glyphs as u32 { o.u32(first + if g > 50 { 23 } else if g > 40 { 13 } else { 0 }); }
        o.i16(1).i16(-2).add(b"png ").add(&[ppem as u8; 5]);
        o.i16(0).i16(0).add(b"dupe").u16(40);
    });
    let (small, large) = (strike(16), strike(64));
    let sbix = bytes(|o| { o.u16(1).u16(1).u32(2).u32(16).u32(16 + small.len() as u32).add(&small).add(&large); });
    // One size, in which glyphs 60 to 61 have a picture each with metrics of its own.
    let cblc = bytes(|o| {
        o.u16(3).u16(0).u32(1).u32(56).u32(0).u32(1).u32(0).add(&[0; 24]).u16(60).u16(61).u8(128).u8(128).u8(32).u8(1);
        o.u16(60).u16(61).u32(8).u16(1).u16(17).u32(4).u32(0).u32(12).u32(24);
    });
    let cbdt = bytes(|o| { o.u16(3).u16(0); for i in 0..2u8 { o.u8(100).u8(90).u8(3).u8(80).u8(120).u32(3).add(&[i; 3]); } });
    vec![(b"sbix", sbix), (b"CBLC", cblc), (b"CBDT", cbdt)]
}

#[test]
fn pictures_are_found_by_their_size() {
    let face = Face::parse(with(&pictures()), 0).unwrap();
    let em = face.units();
    let corner = face.bounds(40).unwrap();
    for (pixels, size) in [(10.0, 16.0f32), (16.0, 16.0), (17.0, 64.0), (200.0, 64.0)] {
        let scale = em / size;
        assert_eq!(face.color(40, pixels, INK), Some(Colored::Picture { png: &[size as u8; 5], left: corner[0] + scale, bottom: corner[1] - 2.0 * scale, scale }));
    }
    // One that is that of another glyph.
    assert!(matches!(face.color(50, 16.0, INK), Some(Colored::Picture { png: [16, ..], .. })));
    assert_eq!(face.color(39, 16.0, INK), None);
    let scale = em / 128.0;
    assert_eq!(face.color(61, 20.0, INK), Some(Colored::Picture { png: &[1; 3], left: 3.0 * scale, bottom: -20.0 * scale, scale }));
}

#[test]
fn damaged_colors_do_no_harm() {
    let (graphs, layers) = graphs();
    let rounds: usize = std::env::var("ROUNDS").ok().and_then(|r| r.parse().ok()).unwrap_or(3000);
    for tables in [colors(&graphs, &layers), pictures()] {
        let size: usize = tables.iter().map(|t| t.1.len()).sum();
        let mut data = with(&tables);
        let (first, whole) = (data.len() - size, data.clone());
        let mut seed = 0x2545_f491_4f6c_dd1du64;
        let mut next = |n: usize| { seed ^= seed << 13; seed ^= seed >> 7; seed ^= seed << 17; (seed >> 20) as usize % n };
        let (mut steps, mut slowest) = (0, std::time::Duration::ZERO);
        for _ in 0..rounds {
            let at: Vec<usize> = (0..1 + next(8)).map(|_| first + if next(3) == 0 { next(size) } else { next(size.min(700)) }).collect();
            for &i in &at { data[i] = match next(4) { 0 => 0, 1 => 0xff, 2 => data[i] ^ 1 << next(8), _ => next(256) as u8 }; }
            let from = std::time::Instant::now();
            let face = Face::parse(&data[..], 0).unwrap();
            for g in (36..52).chain([60, 61, 90]) {
                if let Some(Colored::Acts(a, _)) = face.color(g, 20.0, INK) { steps += a.len(); }
            }
            slowest = slowest.max(from.elapsed());
            for &i in &at { data[i] = whole[i]; }
        }
        println!("{rounds} rounds, {steps} steps, the slowest {slowest:?}");
        assert!(slowest.as_secs() < 2);
    }
}
