//! Long texts in the fonts of the system: shaped in pieces they are glyph for glyph what they are in the whole, and no text that
//! is shaped at a time comes near the end of its budget. Where there are no such fonts it takes those of this repository.
//!
//! `ONLY` picks fonts by a part of their file's name, `SHOW` prints so many differences, and `FONTS` is a folder of more fonts.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::sync::Mutex;

use libshape::{language, Face, Glyph, Plan, Script};

/// A script, a language, whether its words have blanks between them, and some words.
const TEXTS: [(&[u8; 4], &str, bool, &str); 9] = [
    (b"Latn", "en", true, "the office of affairs fjord waffle AVATAR To Wa. Type, Yes! 1/2 quick 3,141 fluffy naïve café Ünder ffi (first) \"quoted\" it's co-operate rhythm Zürich Łódź Tiếng Việt đẹp"),
    (b"Latn", "de", false, "Donau dampf schiff fahrts gesellschaft kapitän öffnung straße auf lage Vater Tasse fließt"),
    (b"Arab", "ar", true, "السلام عليكم ورحمة الله كتاب مدرسة جميل البيت الكبير في المدينة يكتبون لله محمد استقبلناهم شمس وقمر بِسْمِ ٱللَّهِ ١٢٣ مستشفى"),
    (b"Arab", "ar", false, "السلام عليكم ورحمة كتاب مدرسة جميل البيت الكبير المدينة يكتبون محمد استقبلناهم شمس مستشفى قَلَمٌ"),
    // All of it is one word of letters that join. A font whose words slope begins again at the baseline with each piece of that, so
    // heights are left aside here.
    (b"Arab", "fa", false, "بيت سمن كتب فيض نحل قلم شمس عين"),
    (b"Arab", "ur", true, "اردو زبان کی تحریر پاکستان میں ہے اور یہ بہت خوبصورت لکھائی چاہیے مجھے کتابیں پڑھنا پسند ہیں نستعلیق گھر بیٹھے ٹھیک"),
    (b"Deva", "hi", true, "क्षत्रिय हिन्दी भाषा में लिखा हुआ पाठ श्री कृष्ण ज्ञान विद्यार्थी राष्ट्र कार्य द्वारा स्त्री उत्तर प्रदेश दिल्ली की किताबें १२३ र्कि"),
    (b"Khmr", "km", false, "ភាសាខ្មែរ ប្រទេសកម្ពុជា ក្សត្រិយ៍ សួស្តី អរគុណ ស្ត្រី កន្លែង ព្រះរាជាណាចក្រ សៀវភៅ ច្រើន ទៅផ្សារ"),
    (b"Mong", "mn", true, "ᠮᠣᠩᠭᠣᠯ ᠪᠢᠴᠢᠭ ᠬᠡᠯᠡ ᠤᠯᠤᠰ ᠰᠠᠶᠢᠨ ᠪᠠᠶᠢᠨ᠎ᠠ ᠤᠤ ᠨᠣᠮ ᠭᠡᠷ ᠮᠣᠷᠢ ᠡᠬᠡ ᠡᠴᠢᠭᠡ ᠲᠡᠭᠷᠢ ᠭᠠᠵᠠᠷ"),
];

struct Random(u64);
impl Random {
    fn next(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 20) as usize % n
    }
}

fn faces() -> Vec<(String, u32)> {
    let mut all = Vec::new();
    let mut folders: Vec<std::path::PathBuf> = ["/System/Library/Fonts", "/Library/Fonts", "/System/Library/AssetsV2/com_apple_MobileAsset_Font7", "/System/Library/AssetsV2/com_apple_MobileAsset_Font8", "../../fonts"].map(Into::into).to_vec();
    folders.extend(std::env::var_os("FONTS").map(Into::into));
    let only = std::env::var("ONLY").unwrap_or_default();
    while let Some(f) = folders.pop() {
        for e in std::fs::read_dir(f).into_iter().flatten().flatten() {
            let p = e.path();
            if p.is_dir() { folders.push(p) } else if p.extension().is_some_and(|e| e == "ttc" || e == "ttf" || e == "otf") && p.to_string_lossy().contains(&only) {
                all.extend((0..Face::count(&std::fs::read(&p).unwrap())).map(|i| (p.to_string_lossy().into_owned(), i)));
            }
        }
    }
    all.sort();
    all
}
/// Do it for each face, on some threads.
fn each(f: impl Fn(&str, Face) + Sync) -> usize {
    let (all, next) = (faces(), AtomicUsize::new(0));
    std::thread::scope(|s| for _ in 0..std::thread::available_parallelism().map_or(2, |n| n.get()).min(8) {
        s.spawn(|| while let Some((file, i)) = all.get(next.fetch_add(1, Relaxed)) {
            let Ok(face) = Face::parse(std::fs::read(file).unwrap(), *i) else { continue };
            f(&format!("{} {i}", file.rsplit('/').next().unwrap()), face);
        });
    });
    all.len()
}

/// Words in any order, until there are so many bytes.
fn text(r: &mut Random, words: &str, blanks: bool, bytes: usize) -> String {
    let words: Vec<&str> = words.split(' ').collect();
    let mut all = String::new();
    while all.len() < bytes {
        all.push_str(words[r.next(words.len())]);
        if blanks { all.push(' '); }
    }
    all
}

#[test]
fn a_long_text_in_pieces_is_what_it_is_in_the_whole() {
    let show: usize = std::env::var("SHOW").ok().and_then(|s| s.parse().ok()).unwrap_or(3);
    let all = Mutex::new((BTreeMap::<String, (usize, usize)>::new(), Vec::<String>::new()));
    let faces = each(|name, face| {
        for (n, (script, tongue, blanks, words)) in TEXTS.iter().enumerate() {
            let letters: Vec<char> = words.chars().filter(|c| Script::of(*c).name() == **script).collect();
            if letters.iter().filter(|c| face.glyph(**c).is_some()).count() * 10 < letters.len() * 8 { continue; }
            let script = Script::named(script).unwrap();
            let plan = Plan::new(&face, script, language(tongue), script.is_right_to_left(), &[]);
            let text = text(&mut Random(n as u64 + 77), words, *blanks, 6000);
            let (mut whole, mut pieces) = (Vec::new(), Vec::new());
            plan.shape_whole(&text, &mut whole);
            plan.shape(&text, &mut pieces);
            let heights = *tongue != "fa";
            let same = |a: &Glyph, b: &Glyph| (a.id, a.cluster) == (b.id, b.cluster) && [(a.advance, b.advance), (a.x, b.x), (a.y, b.y)].iter().take(if heights { 3 } else { 2 }).all(|(a, b)| (a - b).abs() < 0.01);
            let bad = whole.iter().zip(&pieces).position(|(a, b)| !same(a, b)).or((whole.len() != pieces.len()).then_some(whole.len().min(pieces.len())));
            let mut all = all.lock().unwrap();
            let count = all.0.entry(format!("{} {tongue}{}", String::from_utf8_lossy(&script.name()), if *blanks { "" } else { " without blanks" })).or_default();
            (count.0, count.1) = (count.0 + 1, count.1 + whole.len());
            if let Some(at) = bad {
                let near = |g: &[Glyph]| g[at.saturating_sub(2).min(g.len())..(at + 3).min(g.len())].to_vec();
                let part = whole.get(at).map_or("", |g| &text[g.cluster as usize..]);
                all.1.push(format!("{name}, {tongue}: {} glyphs and {}, from {at} on at byte {:?} ({:?})\n  whole  {:?}\n  pieces {:?}", whole.len(), pieces.len(), whole.get(at).map(|g| g.cluster), part.chars().take(8).collect::<String>(), near(&whole), near(&pieces)));
            }
        }
    });
    let (texts, wrong) = all.into_inner().unwrap();
    for (text, (fonts, glyphs)) in &texts { println!("{text}: {fonts} faces, {glyphs} glyphs"); }
    for w in wrong.iter().take(show) { println!("{w}"); }
    assert!(wrong.is_empty(), "{} texts of {} differ", wrong.len(), texts.values().map(|t| t.0).sum::<usize>());
    assert!(faces > 0 && !texts.is_empty());
}

#[test]
fn what_is_shaped_at_a_time_never_meets_its_budget() {
    let all = Mutex::new(Vec::<(u32, usize, String)>::new());
    each(|name, face| {
        let mut letters: BTreeMap<Script, Vec<char>> = BTreeMap::new();
        for c in (0x21..0x1_f000).filter_map(char::from_u32).filter(|c| !Script::of(*c).is_shared() && face.glyph(*c).is_some()) { letters.entry(Script::of(c)).or_default().push(c); }
        for (script, letters) in letters {
            if letters.len() < 8 { continue; }
            let plan = Plan::new(&face, script, None, script.is_right_to_left(), &[]);
            let mut texts: Vec<String> = TEXTS.iter().filter(|t| *t.0 == script.name()).map(|t| text(&mut Random(5), t.3, t.2, 1024)).collect();
            for seed in 1..5u64 {
                // Any letters, and then a few of them again and again.
                let (mut r, mut made) = (Random(seed * 7919), String::new());
                let few: Vec<char> = (0..if seed % 2 == 0 { 5 } else { letters.len() }).map(|i| if seed % 2 == 0 { letters[r.next(letters.len())] } else { letters[i] }).collect();
                while made.len() < 1024 { made.push(few[r.next(few.len())]); if seed > 2 && r.next(6) == 0 { made.push(' '); } }
                texts.push(made);
            }
            let mut most = 0;
            let mut ask = |mut text: String| {
                while text.len() > 1024 { text.pop(); }
                let steps = plan.shape_whole(&text, &mut Vec::new());
                if steps > most {
                    most = steps;
                    all.lock().unwrap().push((steps, text.len(), format!("{name} {script:?} {:?}", text.chars().take(12).collect::<String>())));
                }
                steps
            };
            let first = texts.into_iter().map(&mut ask).max().unwrap_or(0);
            // What wants much is looked at closely: the same few letters all the way, of which one is changed for as long as it gets worse.
            if first < 1_000_000 { continue; }
            let mut r = Random(99);
            for _ in 0..8 {
                let mut word: Vec<char> = (0..1 + r.next(6)).map(|_| letters[r.next(letters.len())]).collect();
                let mut best = 0;
                for _ in 0..60 {
                    let mut other = word.clone();
                    match r.next(4) {
                        0 if other.len() < 12 => other.insert(r.next(word.len() + 1), if r.next(5) == 0 { ' ' } else { letters[r.next(letters.len())] }),
                        1 if other.len() > 1 => { other.remove(r.next(word.len())); }
                        _ => other[r.next(word.len())] = letters[r.next(letters.len())],
                    }
                    let steps = ask(other.iter().cycle().take(1024).collect());
                    if steps >= best { (word, best) = (other, steps); }
                }
            }
        }
    });
    let mut all = all.into_inner().unwrap();
    all.sort_by_key(|a| std::cmp::Reverse(a.0));
    for (steps, n, name) in all.iter().take(5) { println!("{steps} steps for {n} bytes, {} each: {name}", steps / *n as u32); }
    // What `shape` gives, less a fifth.
    for (steps, n, name) in all { assert!(steps + steps / 4 < 2_000_000 + 5_000 * n as u32, "{steps} steps for {n} bytes: {name}"); }
}
