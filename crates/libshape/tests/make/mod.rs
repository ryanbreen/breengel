//! Fonts that are made here: a small one that every table can be added to, and random tables that are well formed and want as
//! much work as their format lets them.

pub struct Random(pub u64);
impl Random {
    pub fn next(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0.wrapping_mul(0x2545_f491_4f6c_dd1d) >> 20) as usize % n.max(1)
    }
    pub fn of<T: Copy>(&mut self, all: &[T]) -> T { all[self.next(all.len())] }
    /// Few more often than many.
    pub fn many(&mut self, most: usize) -> usize {
        let bits = usize::BITS - most.leading_zeros();
        let some = (1usize << self.next(bits as usize + 1)).min(most);
        1 + self.next(some)
    }
}

/// Bytes of a table.
#[derive(Clone, Default)]
pub struct Out(pub Vec<u8>);
impl Out {
    pub fn u8(&mut self, v: usize) -> &mut Self { self.0.push(v as u8); self }
    pub fn u16(&mut self, v: usize) -> &mut Self { self.0.extend((v as u16).to_be_bytes()); self }
    pub fn u24(&mut self, v: usize) -> &mut Self { self.0.extend(&(v as u32).to_be_bytes()[1..]); self }
    pub fn u32(&mut self, v: usize) -> &mut Self { self.0.extend((v as u32).to_be_bytes()); self }
    pub fn part(&mut self, v: f32) -> &mut Self { self.u16((v * 16384.0) as i16 as u16 as usize) }
    pub fn fixed(&mut self, v: f32) -> &mut Self { self.u32((v * 65536.0) as i32 as u32 as usize) }
    pub fn add(&mut self, other: &[u8]) -> &mut Self { self.0.extend(other); self }
    pub fn all(&mut self, n: usize, mut each: impl FnMut(&mut Self, usize)) -> &mut Self { for i in 0..n { each(self, i); } self }
}
pub fn bytes(f: impl FnOnce(&mut Out)) -> Vec<u8> { let mut o = Out::default(); f(&mut o); o.0 }
/// A table that begins with `head`, then has an offset of 16 bits for each of `uses` into `parts`, and then these. So one part
/// may be there any number of times.
pub fn linked(head: &[usize], parts: &[Vec<u8>], uses: &[usize]) -> Vec<u8> {
    bytes(|o| {
        for &h in head { o.u16(h); }
        let (mut at, mut places) = (2 * head.len() + 2 * uses.len(), Vec::new());
        for p in parts { places.push(at); at += p.len(); }
        for &u in uses { o.u16(if places[u] < 0x10000 { places[u] } else { 0 }); }
        for p in parts { o.add(p); }
    })
}

/// The glyphs of these fonts.
pub const GLYPHS: usize = 400;
/// The blocks of letters that they have: where each begins, and its first glyph.
const BLOCKS: [(usize, usize, usize); 9] = [(0x20, 0x17f, 3), (0x300, 0x36f, 40), (0x5d0, 0x6ff, 60), (0x900, 0xa7f, 9), (0xa80, 0xbff, 9), (0xc00, 0xdff, 9), (0xe00, 0xfff, 8), (0x1000, 0x10ff, 5), (0x1780, 0x17ff, 12)];

pub type Table = ([u8; 4], Vec<u8>);

/// The tables that every font has. There is no U+25CC in it.
pub fn plain() -> Vec<Table> {
    let square = bytes(|o| { o.u16(1).all(4, |o, i| { o.u16([0, 0, 500, 500][i]); }).u16(3).u16(0).add(&[1, 1, 1, 1]).u16(0).u16(500).u16(0).u16(0xfe0c).u16(0).u16(0).u16(500).u16(0); });
    vec![
        (*b"head", bytes(|o| { o.u32(0x10000).u32(0).u32(0).u32(0x5f0f_3cf5).u16(0).u16(1000).add(&[0; 16]).add(&[0; 8]).u16(0).u16(8).u16(2).u16(1).u16(0); })),
        (*b"hhea", bytes(|o| { o.u32(0x10000).u16(800).u16(0xff38).u16(0).add(&[0; 24]).u16(GLYPHS); })),
        (*b"maxp", bytes(|o| { o.u32(0x10000).u16(GLYPHS).add(&[0; 26]); })),
        (*b"hmtx", bytes(|o| { o.all(GLYPHS, |o, i| { o.u16(500 + i % 7).u16(0); }); })),
        (*b"cmap", bytes(|o| {
            o.u16(0).u16(1).u16(3).u16(10).u32(12).u16(12).u16(0).u32(16 + 12 * BLOCKS.len()).u32(0).u32(BLOCKS.len());
            for (first, last, glyph) in BLOCKS { o.u32(first).u32(last).u32(glyph); }
        })),
        (*b"loca", bytes(|o| { o.all(GLYPHS + 1, |o, i| { o.u32(if i == 0 { 0 } else { square.len() }); }); })),
        (*b"glyf", square),
    ]
}
/// A font of `plain` with `tables`, each of which takes the place of one with its name.
pub fn font(tables: &[Table]) -> Vec<u8> {
    let mut all = plain();
    for t in tables {
        all.retain(|p| p.0 != t.0);
        all.push(t.clone());
    }
    bytes(|o| {
        o.u32(0x10000).u16(all.len()).add(&[0; 6]);
        let mut at = 12 + 16 * all.len();
        for (tag, data) in &all { o.add(tag).u32(0).u32(at).u32(data.len()); at += data.len(); }
        for (_, data) in &all { o.add(data); }
    })
}

/// A range of glyphs.
pub fn coverage(from: usize, to: usize) -> Vec<u8> { bytes(|o| { o.u16(2).u16(1).u16(from).u16(to).u16(0); }) }
fn some(r: &mut Random) -> Vec<u8> {
    match r.next(4) {
        0 => { let from = r.next(GLYPHS); coverage(from, from + r.next(GLYPHS - from)) }
        1 => bytes(|o| { let n = r.many(GLYPHS); o.u16(1).u16(n).all(n, |o, i| { o.u16(i * (GLYPHS / n)); }); }),
        _ => coverage(0, GLYPHS - 1),
    }
}
fn classes(r: &mut Random) -> Vec<u8> { bytes(|o| { let n = r.many(40); o.u16(2).u16(n).all(n, |o, i| { let w = GLYPHS / n; o.u16(i * w).u16(i * w + w - 1).u16(r.next(5)); }); }) }

/// A rule in a context: glyphs, or coverages by their offsets, and the lookups that it calls.
fn calls(r: &mut Random, o: &mut Out, count: usize, lookups: usize) { o.all(count, |o, _| { o.u16(r.next(6)).u16(r.next(lookups)); }); }
fn context(r: &mut Random, lookups: usize) -> Vec<u8> {
    let (input, called) = (r.many(60), r.many(60));
    match r.next(3) {
        // By coverages, which are all the same one.
        0 => {
            let cover = some(r);
            let at = 6 + 2 * input + 4 * called;
            bytes(|o| { o.u16(3).u16(input).u16(called).all(input, |o, _| { o.u16(at); }); calls(r, o, called, lookups); o.add(&cover); })
        }
        // By glyphs or classes: one set of rules, which every glyph and every class has.
        kind => {
            let rules: Vec<Vec<u8>> = (0..r.many(6)).map(|_| {
                let (input, called) = (r.many(12), r.many(30));
                bytes(|o| { o.u16(input).u16(called).all(input - 1, |o, _| { o.u16(if kind == 1 { r.next(GLYPHS) } else { r.next(3) }); }); calls(r, o, called, lookups); })
            }).collect();
            let uses: Vec<usize> = (0..r.many(3000)).map(|_| r.next(rules.len())).collect();
            let set = linked(&[uses.len()], &rules, &uses);
            let (cover, class) = (some(r), classes(r));
            let sets = if kind == 1 { GLYPHS } else { 5 };
            bytes(|o| {
                let first = if kind == 1 { 6 } else { 8 } + 2 * sets;
                o.u16(kind).u16(first);
                if kind == 2 { o.u16(first + cover.len()); }
                o.u16(sets).all(sets, |o, _| { o.u16(first + cover.len() + class.len()); }).add(&cover).add(&class).add(&set);
            })
        }
    }
}
fn chained(r: &mut Random, lookups: usize) -> Vec<u8> {
    let (back, input, ahead, called) = (r.next(60), r.many(60), r.next(60), r.many(60));
    let cover = some(r);
    let at = 10 + 2 * (back + input + ahead) + 4 * called;
    bytes(|o| {
        o.u16(3);
        for n in [back, input, ahead] { o.u16(n).all(n, |o, _| { o.u16(at); }); }
        o.u16(called);
        calls(r, o, called, lookups);
        o.add(&cover);
    })
}
fn substitution(r: &mut Random, kind: usize, lookups: usize) -> Vec<u8> {
    let cover = some(r);
    match kind {
        1 => bytes(|o| { o.u16(1).u16(6).u16(r.next(40)).add(&cover); }),
        2 => {
            // Each becomes many, or none.
            let n = if r.next(5) == 0 { 0 } else { r.many(60) };
            bytes(|o| { let at = 6 + 2 * GLYPHS; o.u16(1).u16(at + 2 + 2 * n).u16(GLYPHS).all(GLYPHS, |o, _| { o.u16(at); }).u16(n).all(n, |o, _| { o.u16(r.next(GLYPHS)); }).add(&cover); })
        }
        4 => {
            let rules: Vec<Vec<u8>> = (0..r.many(5)).map(|_| bytes(|o| { let n = r.many(8); o.u16(r.next(GLYPHS)).u16(n).all(n - 1, |o, _| { o.u16(r.next(GLYPHS)); }); })).collect();
            let uses: Vec<usize> = (0..r.many(3000)).map(|_| r.next(rules.len())).collect();
            let set = linked(&[uses.len()], &rules, &uses);
            bytes(|o| { let at = 6 + 2 * GLYPHS; o.u16(1).u16(at).u16(GLYPHS).all(GLYPHS, |o, _| { o.u16(at + cover.len()); }).add(&cover).add(&set); })
        }
        5 => context(r, lookups),
        8 => bytes(|o| {
            let (back, ahead) = (r.next(40), r.next(40));
            let at = 10 + 2 * (back + ahead) + 2 * GLYPHS;
            o.u16(1).u16(at).u16(back).all(back, |o, _| { o.u16(at); }).u16(ahead).all(ahead, |o, _| { o.u16(at); }).u16(GLYPHS).all(GLYPHS, |o, i| { o.u16((i + 1) % GLYPHS); }).add(&cover);
        }),
        _ => chained(r, lookups),
    }
}
fn position(r: &mut Random, kind: usize, lookups: usize) -> Vec<u8> {
    let cover = some(r);
    let anchor = bytes(|o| { o.u16(1).u16(r.next(900)).u16(r.next(900)); });
    match kind {
        1 => bytes(|o| { o.u16(1).u16(8).u16(4).u16(7).add(&cover); }),
        2 => {
            let class = classes(r);
            bytes(|o| { let at = 16 + 5 * 5 * 2; o.u16(2).u16(at).u16(4).u16(0).u16(at + cover.len()).u16(at + cover.len()).u16(5).u16(5).all(25, |o, i| { o.u16(i); }).add(&cover).add(&class); })
        }
        3 => bytes(|o| { let at = 6 + 4 * GLYPHS; o.u16(1).u16(at + anchor.len()).u16(GLYPHS).all(2 * GLYPHS, |o, _| { o.u16(at); }).add(&anchor).add(&cover); }),
        // Marks on letters, and on marks: every glyph is both.
        4 | 6 => bytes(|o| {
            let marks = 12 + cover.len();
            let bases = marks + 2 + 4 * GLYPHS + anchor.len();
            o.u16(1).u16(12).u16(12).u16(1).u16(marks).u16(bases).add(&cover);
            o.u16(GLYPHS).all(GLYPHS, |o, _| { o.u16(0).u16(2 + 4 * GLYPHS); }).add(&anchor);
            o.u16(GLYPHS).all(GLYPHS, |o, _| { o.u16(2 + 2 * GLYPHS); }).add(&anchor);
        }),
        7 => context(r, lookups),
        _ => chained(r, lookups),
    }
}

const FEATURES: [&[u8; 4]; 30] = [
    b"abvm", b"abvs", b"akhn", b"blwf", b"blwm", b"blws", b"calt", b"ccmp", b"curs", b"dist", b"fina", b"half", b"haln", b"init", b"isol", b"kern", b"liga", b"locl", b"mark", b"medi", b"mkmk", b"nukt", b"pref", b"pres", b"pstf", b"psts", b"rkrf", b"rlig", b"rphf", b"vatu",
];
const SCRIPTS: [&[u8; 4]; 18] = [b"DFLT", b"arab", b"beng", b"bng2", b"dev2", b"deva", b"gjr2", b"gujr", b"khmr", b"knd2", b"latn", b"mlm2", b"mlym", b"mym2", b"syrc", b"taml", b"tel2", b"thai"];

/// A table of rules whose lookups are `lists`, a kind and its parts each. Every script has every feature, and each of these `calls`.
pub fn rules(lists: &[(usize, usize, Vec<Vec<u8>>, Vec<usize>)], each: impl Fn(&[u8; 4], usize) -> Vec<usize>, uses: &[usize]) -> Vec<u8> {
    let scripts = bytes(|o| {
        let at = 2 + 6 * SCRIPTS.len();
        o.u16(SCRIPTS.len()).all(SCRIPTS.len(), |o, i| { o.add(SCRIPTS[i]).u16(at); });
        o.u16(4).u16(0).u16(0).u16(0xffff).u16(FEATURES.len()).all(FEATURES.len(), |o, i| { o.u16(i); });
    });
    let features = bytes(|o| {
        let parts: Vec<Vec<u8>> = FEATURES.iter().enumerate().map(|(i, t)| bytes(|o| { let l = each(t, i); o.u16(0).u16(l.len()); for v in l { o.u16(v); } })).collect();
        let mut at = 2 + 6 * parts.len();
        o.u16(parts.len());
        for (t, p) in FEATURES.iter().zip(&parts) { o.add(*t).u16(at); at += p.len(); }
        for p in &parts { o.add(p); }
    });
    // All parts are behind links of 32 bits, as the table is larger than 65,535 bytes soon.
    let ext = |positions: bool| if positions { 9 } else { 7 };
    let positions = lists.iter().any(|l| l.0 >= 100);
    let mut lookups = Out::default();
    let head = 2 + 2 * uses.len();
    let mut places = Vec::new();
    let mut links = Out::default();
    for (_, _, _, subs) in lists { places.push(head + links.0.len()); links.add(&vec![0; 6 + 2 * subs.len()]); }
    let stubs = head + links.0.len();
    let count: usize = lists.iter().map(|l| l.2.len()).sum();
    lookups.u16(uses.len());
    for &u in uses { lookups.u16(places[u]); }
    let (mut stub, mut data) = (0, stubs + 8 * count);
    let (mut made, mut rest) = (Out::default(), Out::default());
    for ((kind, flags, parts, subs), place) in lists.iter().zip(&places) {
        lookups.u16(ext(positions)).u16(*flags).u16(subs.len());
        for &s in subs { lookups.u16(stubs + 8 * (stub + s) - place); }
        for p in parts {
            made.u16(1).u16(kind % 100).u32(data - (stubs + 8 * stub));
            rest.add(p);
            data += p.len();
            stub += 1;
        }
    }
    lookups.add(&made.0).add(&rest.0);
    bytes(|o| { o.u32(0x10000).u16(10).u16(10 + scripts.len()).u16(10 + scripts.len() + features.len()).add(&scripts).add(&features).add(&lookups.0); })
}
/// Random rules of substitution, or of places.
pub fn random_rules(r: &mut Random, positions: bool) -> Vec<u8> {
    let distinct = r.many(24);
    let uses: Vec<usize> = (0..distinct.max(r.many(3000))).map(|i| if i < distinct { i } else { r.next(distinct) }).collect();
    let deep = r.next(2) == 0;
    let lists: Vec<_> = (0..distinct).map(|_| {
        let kind = if positions { r.of(if deep { &[7, 8, 8, 4][..] } else { &[1, 2, 3, 4, 6, 7, 8][..] }) } else { r.of(if deep { &[5, 6, 6, 2][..] } else { &[1, 2, 4, 5, 6, 8][..] }) };
        let parts: Vec<Vec<u8>> = (0..r.many(4)).map(|_| if positions { position(r, kind, uses.len()) } else { substitution(r, kind, uses.len()) }).collect();
        let subs = (0..r.many(1000)).map(|_| r.next(parts.len())).collect();
        (if positions { 100 + kind } else { kind }, r.of(&[0, 0, 8, 1, 2, 9]), parts, subs)
    }).collect();
    let (most, from) = (r.many(400), r.next(uses.len()));
    let count = uses.len();
    rules(&lists, |_, i| { let mut l: Vec<usize> = (0..most.min(count)).map(|k| (from + i * 3 + k) % count).collect(); l.sort_unstable(); l }, &uses)
}
/// Which glyphs are marks: hardly any, many, or nearly all.
pub fn random_kinds(r: &mut Random) -> Vec<u8> {
    let marks = r.of(&[20, 200, 395]);
    bytes(|o| { o.u32(0x10000).u16(12).u16(0).u16(0).u16(0).u16(2).u16(2).u16(0).u16(GLYPHS - marks - 1).u16(1).u16(GLYPHS - marks).u16(GLYPHS - 1).u16(3); })
}

/// Axes, and outlines and widths that vary by as many tuples as there may be.
pub fn variations(r: &mut Random) -> Vec<Table> {
    let axes = r.many(60);
    let tuples = r.many(4000);
    let points = r.many(4000);
    let glyph = {
        // One contour of many points, or a compound of many parts that are compounds of many parts.
        let simple = bytes(|o| { o.u16(1).add(&[0; 8]).u16(points - 1).u16(0).all(points, |o, i| { o.u8(if i % 2 == 0 { 0x37 } else { 0x33 }); }).all(points, |o, i| { o.u8(i % 200); }).all(points, |o, i| { o.u8(i * 7 % 200); }); if o.0.len() % 2 == 1 { o.u8(0); } });
        let mut all = vec![simple];
        for level in 1..8 {
            let parts = r.many(60);
            all.push(bytes(|o| { o.u16(0xffff).add(&[0; 8]).all(parts, |o, i| { o.u16(2 | if i + 1 < parts { 0x20 } else { 0 }).u16(level - 1).u8(i).u8(i); }); }));
        }
        all
    };
    let var = {
        let (shared, headers) = (r.next(2) == 0, tuples.min(60_000 / (4 + 2 * axes)));
        let peak = |o: &mut Out| { o.all(axes, |o, i| { o.part(if i == 0 { 1.0 } else { 0.0 }); }); };
        let data = bytes(|o| { o.u8(0); for _ in 0..2 { let mut left = points + 4; while left > 0 { let n = left.min(64); o.u8(0x80 | (n - 1)); left -= n; } } });
        bytes(|o| {
            let one = 4 + 2 * axes;
            o.u16(headers.min(0xfff) | if shared { 0x8000 } else { 0 }).u16(4 + headers.min(0xfff) * one);
            o.all(headers.min(0xfff), |o, i| { o.u16(if i < 8 { data.len() } else { 0 }).u16(0x8000 | 0x2000); peak(o); });
            if shared { o.u8(0); }
            o.all(8, |o, _| { o.add(&data); });
            if o.0.len() % 2 == 1 { o.u8(0); }
        })
    };
    vec![
        (*b"fvar", bytes(|o| { o.u32(0x10000).u16(16).u16(2).u16(axes).u16(20).u16(0).u16(4); o.all(axes, |o, i| { o.add(&if i == 0 { *b"wght" } else { [b'A', b'A', b'0' + (i / 10) as u8, b'0' + (i % 10) as u8] }).fixed(0.0).fixed(0.0).fixed(100.0).u16(0).u16(0); }); })),
        (*b"gvar", bytes(|o| {
            let at = 20 + 4 * (GLYPHS + 1);
            o.u32(0x10000).u16(axes).u16(0).u32(at).u16(GLYPHS).u16(1).u32(at);
            // Every glyph has the same.
            o.all(GLYPHS + 1, |o, i| { o.u32(if i % 2 == 0 { 0 } else { var.len() }); }).add(&var);
        })),
        (*b"loca", bytes(|o| { let mut at = 0; o.all(GLYPHS + 1, |o, i| { o.u32(at); if i < glyph.len() { at += glyph[i].len(); } }); })),
        (*b"glyf", glyph.concat()),
        (*b"HVAR", bytes(|o| { o.u32(0x10000).u32(20).u32(0).u32(0).u32(0).add(&store(r, axes)); })),
    ]
}
/// A store of as many regions as there may be, which each of its deltas uses.
fn store(r: &mut Random, axes: usize) -> Vec<u8> {
    let regions = r.many((60_000 / (6 * axes)).min(4000));
    let list = bytes(|o| { o.u16(axes).u16(regions).all(regions * axes, |o, _| { o.part(0.0).part(r.of(&[0.0, 0.5, 1.0])).part(1.0); }); });
    bytes(|o| {
        o.u16(1).u32(12).u16(1).u32(12 + list.len()).add(&list);
        o.u16(GLYPHS).u16(0).u16(regions).all(regions, |o, i| { o.u16(i); }).all(GLYPHS * regions.min(200), |o, i| { o.u8(i); });
    })
}

/// A number as a charstring has it: whole, or in 65,536ths.
fn number(r: &mut Random, o: &mut Out) {
    match r.next(4) { 0 => { o.u8(28).u16(r.next(65536)); } 1 => { o.u8(255).u32(r.of(&[0x7fff_ffff, 0x8000_0000, 1, 0xffff_0000, 0x1_0000])); } _ => { o.u8(32 + r.next(215)); } }
}
/// PostScript outlines: subroutines that call each other, sums that grow, blends of many regions, and places out of range.
pub fn postscript(r: &mut Random, second: bool) -> Vec<Table> {
    let index = |parts: &[Vec<u8>]| bytes(|o| {
        if second { o.u32(parts.len()); } else { o.u16(parts.len()); }
        if parts.is_empty() { return; }
        o.u8(4);
        let mut at = 1;
        o.u32(at);
        for p in parts { at += p.len(); o.u32(at); }
        for p in parts { o.add(p); }
    });
    let count = r.many(300);
    let mut program = |deep: bool| bytes(|o| {
        for _ in 0..r.many(60) {
            match r.next(if second { 12 } else { 14 }) {
                0..=2 if deep => { let bias = 107; let n = r.next(count) as i32 - bias; o.u8(28).u16(n as i16 as u16 as usize).u8(r.of(&[10, 29])); }
                0 | 1 => { for _ in 0..r.many(40) { number(r, o); } o.u8(r.of(&[5, 6, 7, 8, 24, 25, 26, 27, 30, 31])); }
                2 | 3 => { number(r, o); number(r, o); o.u8(21); }
                4 if second => { for _ in 0..r.many(300) { number(r, o); } o.u8(32 + 107 + r.next(20)).u8(16); }
                4 | 5 => { for _ in 0..r.many(40) { number(r, o); } o.u8(r.of(&[1, 3, 18, 19, 20, 23])).u8(255); }
                6 if second => { o.u8(139).u8(15); }
                // Sums, products, quotients, roots, and places to keep them, which the first version has.
                6..=9 => { number(r, o); number(r, o); number(r, o); o.u8(12).u8(r.of(&[3, 4, 5, 9, 10, 11, 12, 14, 15, 18, 20, 21, 22, 23, 24, 24, 24, 26, 27, 28, 29, 30])); }
                10 => { for _ in 0..13 { number(r, o); } o.u8(12).u8(r.of(&[34, 35, 36, 37])); }
                11 => { o.u8(r.next(256)); }
                12 => { for _ in 0..30 { number(r, o); o.u8(12).u8(27).u8(12).u8(24); } }
                _ => { number(r, o); number(r, o); o.u8(12).u8(24).u8(139 + r.next(33)).u8(12).u8(20); }
            }
        }
    });
    let glyphs: Vec<Vec<u8>> = (0..GLYPHS.min(60)).map(|_| program(true)).collect();
    let calls: Vec<Vec<u8>> = (0..count).map(|i| program(i % 3 != 0)).collect();
    let (glyphs, calls) = (index(&glyphs), index(&calls));
    let five = |o: &mut Out, v: usize| { o.u8(29).u32(v); };
    if second {
        let store = store(r, 1);
        let top = 5 + 6 + 6 + 7;
        let calls_at = top;
        let (glyphs_at, store_at) = (calls_at + calls.len(), calls_at + calls.len() + glyphs.len());
        let fonts_at = store_at + 2 + store.len();
        let private = bytes(|o| { o.u8(139 + 2).u8(19); });
        let font = |at: usize| index(&[bytes(|o| { five(o, private.len()); five(o, at); o.u8(18); })]);
        let private_at = fonts_at + font(0).len();
        let table = bytes(|o| {
            o.u8(2).u8(0).u8(5).u16(19);
            five(o, glyphs_at); o.u8(17);
            five(o, store_at); o.u8(24);
            five(o, fonts_at); o.u8(12).u8(36);
            o.add(&calls).add(&glyphs).u16(store.len()).add(&store).add(&font(private_at)).add(&private).add(&calls);
        });
        vec![(*b"CFF2", table), (*b"fvar", bytes(|o| { o.u32(0x10000).u16(16).u16(2).u16(1).u16(20).u16(0).u16(4).add(b"wght").fixed(0.0).fixed(0.0).fixed(100.0).u16(0).u16(0); }))]
    } else {
        let names = index(&[b"A".to_vec()]);
        let top = index(&[vec![0; 6 + 11]]);
        let none = index(&[]);
        let glyphs_at = 4 + names.len() + top.len() + none.len() + calls.len();
        let private_at = glyphs_at + glyphs.len();
        let private = bytes(|o| { o.u8(139 + 2).u8(19); });
        let top = index(&[bytes(|o| { five(o, glyphs_at); o.u8(17); five(o, private.len()); five(o, private_at); o.u8(18); })]);
        vec![(*b"CFF ", bytes(|o| { o.u8(1).u8(0).u8(4).u8(4).add(&names).add(&top).add(&none).add(&calls).add(&glyphs).add(&private).add(&calls); }))]
    }
}

/// A font of the first version whose every glyph is `program`, with `more` in its first dictionary.
pub fn one_program(program: &[u8], more: &[u8]) -> Vec<Table> {
    let index = |parts: &[&[u8]]| bytes(|o| {
        o.u16(parts.len()).u8(4);
        let mut at = 1;
        o.u32(at);
        for p in parts { at += p.len(); o.u32(at); }
        for p in parts { o.add(p); }
    });
    let (names, glyphs, calls) = (index(&[b"A"]), index(&vec![program; 2]), index(&[&[14]]));
    let top = |at: usize| index(&[&bytes(|o| { o.add(more).u8(29).u32(at).u8(17); })]);
    let at = 4 + names.len() + top(0).len() + 2 + calls.len();
    vec![(*b"CFF ", bytes(|o| { o.u8(1).u8(0).u8(4).u8(4).add(&names).add(&top(at)).u16(0).add(&calls).add(&glyphs); }))]
}

/// Apple's machines of states, whose tables are random: some go round without moving on.
pub fn machines(r: &mut Random) -> Vec<Table> {
    let machine = |r: &mut Random, kind: usize| {
        let (classes, states, entries) = (4 + r.next(4), 2 + r.next(6), 2 + r.next(12));
        let class = bytes(|o| { o.u16(8).u16(0).u16(GLYPHS).all(GLYPHS, |o, _| { o.u16(if classes > 4 { 4 + r.next(classes - 4) } else { 1 }); }); });
        let extra = match kind { 1 => 4, 2 => 2, 5 => 4, _ => 0 };
        let head = 16 + [0, 4, 12, 0, 0, 4][kind];
        let (class_at, state_at) = (head, head + class.len());
        let entry_at = state_at + 2 * classes * states;
        let after = entry_at + entries * (4 + extra);
        bytes(|o| {
            o.u32(classes).u32(class_at).u32(state_at).u32(entry_at);
            o.all([0, 1, 3, 0, 0, 1][kind], |o, i| { o.u32(after + 64 * i); });
            o.add(&class).all(classes * states, |o, _| { o.u16(r.next(entries)); });
            o.all(entries, |o, _| { o.u16(r.next(states)).u16(r.of(&[0, 0x4000, 0x8000, 0xc000, 0xa000, 0xe3ff, 0x4421, 0xffff, 0x8005])).all(extra / 2, |o, _| { o.u16(r.next(60)); }); });
            o.all(400, |o, _| { o.u16(r.next(GLYPHS)); });
        })
    };
    let mut parts = Vec::new();
    for _ in 0..r.many(60) {
        let kind = r.of(&[0, 1, 2, 4, 5]);
        let body = if kind == 4 { bytes(|o| { o.u16(8).u16(0).u16(GLYPHS).all(GLYPHS, |o, i| { o.u16((i + 1) % GLYPHS); }); }) } else { machine(r, kind) };
        parts.push(bytes(|o| { o.u32(12 + body.len()).u32(kind | r.of(&[0, 0x4000_0000, 0x2000_0000])).u32(1).add(&body); }));
    }
    let chain = bytes(|o| { let len: usize = parts.iter().map(Vec::len).sum(); o.u32(1).u32(16 + len).u32(0).u32(parts.len()); for p in &parts { o.add(p); } });
    let chains = r.many(40);
    vec![(*b"morx", bytes(|o| { o.u16(2).u16(0).u32(chains).all(chains, |o, _| { o.add(&chain); }); }))]
}

/// Graphs of color whose parts are shared, so that they are much larger than they look.
pub fn colors(r: &mut Random) -> Vec<Table> {
    let layers = 1 + r.many(200);
    let mut paints: Vec<Vec<u8>> = Vec::new();
    for i in 0..layers {
        let rest = layers - i - 1;
        paints.push(bytes(|o| match r.next(6) {
            // What comes later, twice and more.
            0 | 1 if rest > 1 => { o.u8(1).u8(rest.min(200)).u32(i + 1); }
            2 => { o.u8(10).u24(6).u16(r.next(GLYPHS)).u8(2).u16(0).part(1.0); }
            3 => { o.u8(11).u16(r.next(4)); }
            4 => { o.u8(32).u24(8).u8(r.next(28)).u24(8).u8(2).u16(0).part(0.5); }
            _ => { o.u8(10).u24(6).u16(r.next(GLYPHS)).u8(6).u24(16).all(6, |o, _| { o.u16(r.next(1000)); }).u8(0).u16(60).all(60, |o, i| { o.part(i as f32 / 60.0).u16(0).part(1.0); }); }
        }));
    }
    vec![
        (*b"CPAL", bytes(|o| { o.u16(0).u16(1).u16(1).u16(1).u32(14).u16(0).add(&[9, 8, 7, 255]); })),
        (*b"COLR", bytes(|o| {
            let bases = 34;
            let list = bases + 4 + 6 * 4 + 6;
            o.u16(1).u16(0).u32(0).u32(0).u16(0).u32(bases).u32(list).u32(0).u32(0).u32(0);
            // Four glyphs begin at the first layers.
            o.u32(4).all(4, |o, i| { o.u16(i).u32(28); }).u8(1).u8(layers.min(255)).u32(0);
            o.u32(layers);
            let mut at = 4 + 4 * layers;
            for p in &paints { o.u32(at); at += p.len(); }
            for p in &paints { o.add(p); }
        })),
    ]
}
