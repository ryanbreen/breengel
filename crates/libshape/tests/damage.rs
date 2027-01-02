//! Damaged fonts: none may stop the program, keep it for long, or make it ask for much memory.
//!
//! The run of every day damages the fonts of this repository a few thousand times. `FONTS` is a folder of more of them, and
//! `ROUNDS` how often each is damaged. A panic that the library catches counts as one.

use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering::Relaxed};
use std::time::{Duration, Instant};

use libshape::path::{Outlines, Path};
use libshape::{Face, Feature, Glyph, Plan, Script};

const WORDS: &[(&str, &str)] = &[
    ("Latn", "Affine e\u{301}\u{323}fficient 1/2 T\u{200d}o"), ("Arab", "بِسْمِ ٱللَّٰهِ نیم‌فاصله لا"), ("Hebr", "שָׁלוֹם בײַ"), ("Deva", "क्षत्रिय र्कि ड्‌म श्री"), ("Beng", "র্ক্ষো ক্ষৌ"),
    ("Guru", "ਪੰਜਾਬੀ ਸ਼੍ਰੀ"), ("Gujr", "ગુજરાતી ર્ક્ષિ"), ("Orya", "ଓଡ଼ିଆ କ୍ଷ୍ମୋ"), ("Taml", "தமிழ் கொளகௌ ஸ்ரீ"), ("Telu", "తెలుగు క్ష్మీ స్ట్రే"), ("Knda", "ಕನ್ನಡ ರ್ಕ್ಷೋ"), ("Mlym", "മലയാളം ക്ഷ്ണോ ന്റെ"),
    ("Sinh", "සිංහල ක්‍ෂ්‍රෝ"), ("Khmr", "ខ្មែរ ស្ត្រី កោះ"), ("Laoo", "ລາວ ນ້ຳ"), ("Thai", "ไทย น้ำ ปู่"), ("Mymr", "မြန်မာ က္ကျွှော် င်္ဂ"), ("Tibt", "བོད་སྐད་རྒྱུ"), ("Syrc", "ܣܘܪܝܝܐ ܐܕܐ"), ("Java", "ꦧꦱꦗꦮ ꦏꦿꦺꦴ"), ("Hang", "한글 각"), ("Mong", "ᠮᠣᠩᠭᠣᠯ"),
];

struct Random(u64);
impl Random {
    fn next(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0.wrapping_mul(0x2545_f491_4f6c_dd1d) >> 20) as usize % n.max(1)
    }
}

/// Use all of a font: its glyphs, its places, its measures, and the shaping of the scripts that it says it has.
fn all_of(data: &[u8], index: u32, random: &mut Random, scripts: &[usize]) -> usize {
    let Ok(face) = Face::parse(data, index) else { return 0 };
    let axes: Vec<_> = face.axes().iter().map(|a| (a.tag, [a.least, a.most, (a.normal + a.most) / 2.0][random.next(3)])).collect();
    let face = if axes.is_empty() || random.next(2) == 0 { face } else { face.varied(&axes) };
    let _ = (face.metrics(), face.tracking(14.0));
    let mut path = Path::new();
    for _ in 0..8 {
        path.clear();
        let _ = face.outline(random.next(face.glyphs().into()) as u32, &mut path);
    }
    let mut out: Vec<Glyph> = Vec::new();
    let features = [Feature::new(b"dlig", 1), Feature { tag: *b"smcp", value: 1, range: 2..5 }, Feature::new(b"salt", 2)];
    for &i in scripts {
        let (name, text) = WORDS[i];
        let script = Script::named(name.as_bytes().try_into().unwrap()).unwrap();
        let plan = Plan::new(&face, script, libshape::language("ur"), script.is_right_to_left(), &features[..random.next(4)]);
        plan.shape(text, &mut out);
    }
    for g in out.iter().take(8) {
        path.clear();
        let _ = (face.bounds(g.id), face.outline(g.id.into(), &mut path));
    }
    out.len()
}

/// The tables of a face: their names, where they are, and how long. A damaged number is more telling in some than in others.
fn tables(data: &[u8], index: u32) -> Vec<([u8; 4], usize, usize)> {
    let u32 = |at: usize| data.get(at..at + 4).map_or(0, |b| u32::from_be_bytes(b.try_into().unwrap()) as usize);
    let first = if data.starts_with(b"ttcf") { u32(12 + index as usize * 4) } else { 0 };
    (0..u32(first + 2) & 0xffff).map(|i| first + 12 + i * 16).filter(|at| at + 16 <= data.len()).map(|at| (data[at..at + 4].try_into().unwrap(), u32(at + 8), u32(at + 12))).filter(|t| t.1 + t.2 <= data.len() && t.2 > 0).collect()
}

#[test]
fn damaged_fonts_do_no_harm() {
    let mut files: Vec<std::path::PathBuf> = vec!["../../fonts".into()];
    let mut fonts = Vec::new();
    let asked = std::env::var_os("FONTS");
    files.extend(asked.iter().flat_map(|f| std::env::split_paths(f)));
    while let Some(f) = files.pop() {
        if f.is_dir() {
            files.extend(std::fs::read_dir(f).unwrap().flatten().map(|e| e.path()));
        } else if f.extension().is_some_and(|e| e == "ttf" || e == "otf" || e == "ttc") && f.metadata().is_ok_and(|m| m.len() < 2_500_000) {
            fonts.push(f);
        }
    }
    fonts.sort();
    assert!(!fonts.is_empty());
    let rounds: usize = std::env::var("ROUNDS").ok().and_then(|r| r.parse().ok()).unwrap_or(400);
    let (next, done, shaped, slowest) = (AtomicUsize::new(0), AtomicUsize::new(0), AtomicUsize::new(0), AtomicU64::new(0));
    let failed = std::sync::Mutex::new(Vec::new());
    thread_local!(static PANIC: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) });
    std::panic::set_hook(Box::new(|info| { let what = info.to_string().replace('\n', " "); PANIC.with(|p| { p.borrow_mut().get_or_insert(what); }) }));
    std::thread::scope(|s| {
        for _ in 0..std::thread::available_parallelism().map_or(4, |n| n.get()).min(8) {
            s.spawn(|| loop {
                let Some(file) = fonts.get(next.fetch_add(1, Relaxed)) else { return };
                let whole = std::fs::read(file).unwrap();
                let count = Face::count(&whole).max(1);
                let Ok(face) = Face::parse(&whole[..], 0) else { continue };
                let mut scripts: Vec<usize> = (0..WORDS.len()).filter(|&i| WORDS[i].1.chars().take(3).all(|c| face.glyph(c).is_some())).collect();
                if scripts.is_empty() { scripts.push(0); }
                let mut data = whole.clone();
                for round in 0..rounds {
                    let seed = (round as u64 + 1).wrapping_mul(0x9e37_79b9_7f4a_7c15) ^ whole.len() as u64;
                    let mut random = Random(seed | 1);
                    let index = random.next(count as usize) as u32;
                    let tables = tables(&whole, index);
                    let small: Vec<_> = tables.iter().filter(|t| !matches!(&t.0, b"glyf" | b"name" | b"CFF " | b"loca" | b"hmtx" | b"post" | b"DSIG" | b"fpgm" | b"prep" | b"cvt ")).collect();
                    let mut changed = Vec::new();
                    for _ in 0..=random.next(12) {
                        let t = if random.next(4) == 0 || small.is_empty() { tables[random.next(tables.len())] } else { *small[random.next(small.len())] };
                        // The beginning of a table has its counts and offsets.
                        let at = t.1 + if random.next(2) == 0 { random.next(t.2.min(96)) } else { random.next(t.2) };
                        changed.push(at);
                        data[at] = match random.next(4) { 0 => 0, 1 => 0xff, 2 => data[at] ^ 1 << random.next(8), _ => random.next(256) as u8 };
                    }
                    let end = if random.next(8) == 0 { random.next(data.len()) } else { data.len() };
                    let chosen = [scripts[random.next(scripts.len())], scripts[random.next(scripts.len())]];
                    let from = Instant::now();
                    if let Ok(n) = catch_unwind(AssertUnwindSafe(|| all_of(&data[..end], index, &mut random, &chosen))) { shaped.fetch_add(n, Relaxed); }
                    if let Some(what) = PANIC.take() { failed.lock().unwrap().push(format!("{} round {round}: {what}", file.display())); }
                    let time = from.elapsed();
                    slowest.fetch_max(time.as_micros() as u64, Relaxed);
                    if time > Duration::from_secs(3) { failed.lock().unwrap().push(format!("{} round {round}: took {time:?}", file.display())); }
                    done.fetch_add(1, Relaxed);
                    for at in changed { data[at] = whole[at]; }
                }
            });
        }
    });
    let _ = std::panic::take_hook();
    let failed = failed.into_inner().unwrap();
    println!("{} fonts, damaged {} times, {} glyphs, the slowest {} ms, {} failures", fonts.len(), done.into_inner(), shaped.into_inner(), slowest.into_inner() / 1000, failed.len());
    for f in failed.iter().take(40) { println!("  {f}"); }
    assert!(failed.is_empty());
}
