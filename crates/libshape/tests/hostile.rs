//! Fonts that are well formed and want much work: many lookups that call each other, tables that are used again and again, deep
//! subroutines and graphs, and as many regions, tuples, and points as their numbers can say. Each is made here from a seed.
//!
//! Nothing that is asked of one may take longer than `LIMIT` in a release build, and nothing may panic, also where the panic
//! would be caught. `ROUNDS` is how many fonts there are, and `SEED` the first.

mod make;

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering::Relaxed};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use libshape::path::{Outlines, Path};
use libshape::colors::Colored;
use libshape::{Face, Feature, Glyph, Plan, Script};
use make::{bytes, coverage, font, rules, Random, Table, GLYPHS};

const LIMIT: Duration = Duration::from_millis(if cfg!(debug_assertions) { 2_000 } else { 50 });

const TEXTS: [(&[u8; 4], u32, u32); 20] = [
    (b"Latn", 0x61, 0x17f), (b"Latn", 0x300, 0x36f), (b"Arab", 0x620, 0x6d3), (b"Hebr", 0x5d0, 0x5ea), (b"Syrc", 0x710, 0x74a), (b"Deva", 0x900, 0x97f), (b"Beng", 0x980, 0x9fe), (b"Guru", 0xa01, 0xa76), (b"Gujr", 0xa81, 0xaff), (b"Orya", 0xb01, 0xb77),
    (b"Taml", 0xb82, 0xbfa), (b"Telu", 0xc00, 0xc7f), (b"Knda", 0xc80, 0xcf3), (b"Mlym", 0xd00, 0xd7f), (b"Sinh", 0xd81, 0xdf4), (b"Thai", 0xe01, 0xe5b), (b"Laoo", 0xe81, 0xedf), (b"Tibt", 0xf00, 0xfda), (b"Mymr", 0x1000, 0x109f), (b"Khmr", 0x1780, 0x17f9),
];
/// The letters that decide most in each script: one that may become a hook, viramas, joiners, and a mark.
const TELLING: [u32; 14] = [0x200d, 0x200c, 0x94d, 0x930, 0x9cd, 0xacd, 0xab0, 0xa95, 0xc4d, 0xd4d, 0xd4e, 0xd15, 0x17d2, 0x301];

fn text(r: &mut Random, (_, first, last): (&[u8; 4], u32, u32), most: usize) -> String {
    let (mut s, size) = (String::new(), if r.next(3) == 0 { most } else { r.many(most) });
    let few: Vec<char> = (0..4).filter_map(|_| char::from_u32(first + r.next((last - first) as usize) as u32)).collect();
    let narrow = r.next(3) == 0;
    while s.len() + 4 < size.max(8) {
        let c = match r.next(8) { 0 => char::from_u32(r.of(&TELLING)), 1..=3 if narrow => few.first().copied(), _ if narrow => Some(r.of(&few)), _ => char::from_u32(first + r.next((last - first + 1) as usize) as u32) };
        s.extend(c);
    }
    s
}

fn tables(r: &mut Random) -> Vec<Table> {
    let mut all = Vec::new();
    match r.next(12) {
        0 => all.extend(make::variations(r)),
        1 => all.extend(make::postscript(r, true)),
        2 => all.extend(make::postscript(r, false)),
        3 => all.extend(make::machines(r)),
        4 => all.extend(make::colors(r)),
        _ => {}
    }
    if all.is_empty() || r.next(4) == 0 {
        all.push((*b"GDEF", make::random_kinds(r)));
        if r.next(4) > 0 { all.push((*b"GSUB", make::random_rules(r, false))); }
        if r.next(2) > 0 { all.push((*b"GPOS", make::random_rules(r, true))); }
    }
    all
}

/// The times of what was asked, each the best of some where it was long: a machine that does other things too is slow at times.
#[derive(Default)]
struct Times(BTreeMap<&'static str, (Duration, u64)>);
impl Times {
    fn of<T>(&mut self, what: &'static str, seed: u64, mut ask: impl FnMut() -> T) -> T {
        let mut best = Duration::MAX;
        for _ in 0..8 {
            let from = Instant::now();
            let got = ask();
            best = best.min(from.elapsed());
            if best < LIMIT / 2 {
                self.add(what, best, seed);
                return got;
            }
        }
        self.add(what, best, seed);
        ask()
    }
    fn add(&mut self, what: &'static str, time: Duration, seed: u64) {
        let most = self.0.entry(what).or_default();
        *most = (*most).max((time, seed));
    }
}

/// What came of it: glyphs of texts, steps of outlines, and steps of colored glyphs. Fonts that are refused would prove nothing.
fn all_of(seed: u64, times: &mut Times) -> [usize; 3] {
    let r = &mut Random(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1);
    let data: std::sync::Arc<[u8]> = font(&tables(r)).into();
    let Ok(face) = times.of("parse", seed, || Face::parse(data.clone(), 0)) else { return [0; 3] };
    let face = if face.axes().is_empty() { face } else { times.of("varied", seed, || face.varied(&[(*b"wght", 70.0)])) };
    times.of("metrics", seed, || (face.metrics(), face.tracking(12.0)));
    let mut glyphs = Vec::new();
    for _ in 0..3 {
        let what = r.of(&TEXTS);
        let (script, text) = (Script::named(what.0).unwrap(), text(r, what, 1024));
        let features = [Feature::new(b"liga", 1), Feature { tag: *b"calt", value: 1, range: 1..7 }];
        let plan = times.of("plan", seed, || Plan::new(&face, script, None, script.is_right_to_left(), &features[..seed as usize % 3]));
        times.of("shape", seed, || { glyphs.clear(); plan.shape(&text, &mut glyphs); });
    }
    let mut path = Path::new();
    let (mut steps, mut acts) = (0, 0);
    for g in (0..10).chain([GLYPHS as u32 - 1]) {
        times.of("outline", seed, || { path.clear(); face.outline(g, &mut path).is_ok() });
        steps += path.steps.len();
        if let Some(Colored::Acts(a, _)) = times.of("color", seed, || face.color(g, 20.0, [0, 0, 0, 255])) { acts += a.len(); }
        times.of("advance", seed, || face.advance(g as u16));
    }
    [glyphs.len(), steps, acts]
}

fn number(name: &str, default: u64) -> u64 {
    std::env::var(name).ok().and_then(|v| v.parse().ok()).unwrap_or(default)
}

#[test]
fn what_wants_much_work_gets_its_due_and_no_more() {
    let (rounds, first) = (number("ROUNDS", if cfg!(debug_assertions) { 60 } else { 600 }), number("SEED", 1));
    let (next, made) = (AtomicU64::new(first), [0; 3].map(AtomicUsize::new));
    let panics = Mutex::new(BTreeMap::<String, u64>::new());
    let all = Mutex::new(Times::default());
    static WHERE: Mutex<Vec<String>> = Mutex::new(Vec::new());
    let usual = std::panic::take_hook();
    std::panic::set_hook(Box::new(|info| WHERE.lock().unwrap().push(info.to_string())));
    std::thread::scope(|s| {
        for _ in 0..number("THREADS", std::thread::available_parallelism().map_or(2, |n| n.get() as u64 / 2).clamp(1, 8)) {
            s.spawn(|| {
                let mut times = Times::default();
                loop {
                    let seed = next.fetch_add(1, Relaxed);
                    if seed >= first + rounds { break; }
                    if let Ok(n) = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| all_of(seed, &mut times))) { for (all, n) in made.iter().zip(n) { all.fetch_add(n, Relaxed); } }
                    for w in WHERE.lock().unwrap().drain(..) { panics.lock().unwrap().entry(w.replace('\n', " ")).or_insert(seed); }
                }
                let mut all = all.lock().unwrap();
                for (what, (time, seed)) in times.0 { all.add(what, time, seed); }
            });
        }
    });
    std::panic::set_hook(usual);
    let (times, panics) = (all.into_inner().unwrap().0, panics.into_inner().unwrap());
    let made = made.map(AtomicUsize::into_inner);
    println!("{rounds} fonts from seed {first}: {made:?} glyphs of texts, steps of outlines, and steps of colored glyphs; the longest: {times:?}");
    for (what, seed) in &panics { println!("seed {seed}: {what}"); }
    assert!(made.iter().all(|&n| n > 10 * rounds as usize), "the fonts do not do what they are for");
    assert!(panics.is_empty(), "{} different panics", panics.len());
    let long: Vec<_> = times.iter().filter(|t| t.1.0 > LIMIT).collect();
    assert!(long.is_empty(), "longer than {LIMIT:?}: {long:?}");
}

fn shaped(tables: &[Table], script: &[u8; 4], text: &str) -> Vec<Glyph> {
    let face = Face::parse(font(tables), 0).unwrap();
    let script = Script::named(script).unwrap();
    let mut out = Vec::new();
    Plan::new(&face, script, None, script.is_right_to_left(), &[]).shape(text, &mut out);
    out
}
#[test]
fn a_hook_without_the_dotted_circle_has_nothing_to_stand_on() {
    // U+0D4E goes on the letter after it. Here there is none, and the font has no circle to put in its place.
    let table = rules(&[(1, 0, vec![bytes(|o| { o.u16(1).u16(6).u16(0).add(&coverage(0, GLYPHS - 1)); })], vec![0])], |_, _| vec![0], &[0]);
    for text in ["\u{d4e}", "\u{d4e}\u{d4d}", "\u{d4e}\u{200d}\u{d4e}", "\u{d15}\u{d4d}\u{d4e}"] {
        assert!(!shaped(&[(*b"GSUB", table.clone())], b"Mlym", text).is_empty());
    }
}

#[test]
fn a_syllable_that_loses_its_letter_is_put_in_order_still() {
    let glyph = |c: char| Face::parse(font(&[]), 0).unwrap().glyph(c).unwrap() as usize;
    let (ra, virama, ta) = (glyph('\u{ab0}'), glyph('\u{acd}'), glyph('\u{aa4}'));
    // Ra and virama become the hook. Ta becomes nothing at all.
    let hook = bytes(|o| { o.u16(1).u16(18).u16(1).u16(8).u16(1).u16(4).u16(300).u16(2).u16(virama).add(&coverage(ra, ra)); });
    let gone = bytes(|o| { o.u16(1).u16(10).u16(1).u16(8).u16(0).add(&coverage(ta, ta)); });
    let table = rules(&[(4, 0, vec![hook], vec![0]), (2, 0, vec![gone], vec![0])], |tag, _| match tag { b"rphf" => vec![0], b"akhn" => vec![1], _ => vec![] }, &[0, 1]);
    assert!(!shaped(&[(*b"GSUB", table)], b"Gujr", "\u{ab0}\u{acd}\u{a95}\u{acd}\u{aa4}").is_empty());
}

#[test]
fn numbers_of_an_outline_that_run_over_are_no_places_in_the_font() {
    let glyph = |program: &[u8], more: &[u8]| {
        let face = Face::parse(font(&make::one_program(program, more)), 0).unwrap();
        let mut path = Path::new();
        face.outline(0, &mut path).map(|()| path.steps.len())
    };
    // A square, which shows that such a font is read.
    let square = [239, 239, 21, 239, 239, 39, 39, 6, 14];
    assert!(glyph(&square, &[]).unwrap() > 3);
    // The store of variations at 1e300.
    assert!(glyph(&square, &[30, 0x1b, 0x30, 0x0f, 24]).is_ok());
    let (large, times) = ([28, 125, 0], [12, 24]);
    let power = |n: usize| { let mut all = large.to_vec(); for _ in 1..n { all.extend(large); all.extend(times); } all };
    // A subroutine, and a place on the stack, by numbers that are larger than any of the machine's.
    for (n, end) in [(3, &[10u8][..]), (3, &[29]), (6, &[12, 29]), (30, &[12, 29]), (6, &[12, 30]), (30, &[139, 12, 30])] {
        let mut program = vec![139, 139, 139];
        program.extend(power(n));
        program.extend(end);
        program.push(14);
        let _ = glyph(&program, &[]);
    }
}

#[test]
fn hundreds_of_marks_on_one_letter_are_each_put_on_it() {
    let anchor = |x: usize, y: usize| bytes(|o| { o.u16(1).u16(x).u16(y); });
    let [mark, letter] = ['\u{301}', 'q'].map(|c| Face::parse(font(&[]), 0).unwrap().glyph(c).unwrap() as usize);
    let on = bytes(|o| {
        o.u16(1).u16(12).u16(22).u16(1).u16(32).u16(44).add(&coverage(mark, mark)).add(&coverage(letter, letter));
        o.u16(1).u16(0).u16(6).add(&anchor(10, 20));
        o.u16(1).u16(4).add(&anchor(250, 700));
    });
    let kinds = bytes(|o| { o.u32(0x10000).u16(12).u16(0).u16(0).u16(0).u16(2).u16(1).u16(mark).u16(mark).u16(3); });
    // As often as a font may ask for it.
    let uses = vec![0; 300];
    let table = rules(&[(104, 0, vec![on], vec![0])], |tag, _| if tag == b"mark" { (0..300).collect() } else { vec![] }, &uses);
    let text = format!("q{}", "\u{301}".repeat(500));
    let face = Face::parse(font(&[(*b"GDEF", kinds), (*b"GPOS", table)]), 0).unwrap();
    let plan = Plan::new(&face, Script::named(b"Latn").unwrap(), None, false, &[]);
    let (mut out, mut times) = (Vec::new(), Times::default());
    times.of("marks", 0, || { out.clear(); plan.shape(&text, &mut out); });
    assert!(times.0["marks"].0 < LIMIT, "{:?}", times.0);
    assert_eq!(out.len(), 501);
    let width = out[0].advance;
    for g in &out[1..] { assert_eq!((g.x, g.y, g.advance), (250.0 - 10.0 - width, 680.0, 0.0)); }
}
