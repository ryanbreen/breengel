//! The shaping of `libshape` beside what Core Text draws from the same fonts.
//!
//! The words are the names of languages, countries, scripts, and currencies that macOS has in each language. Each is laid out
//! by both at one point for a unit of the font, and its glyphs, their places, and the width are compared, then the outlines of the
//! glyphs. It is not for every run: it is ignored unless asked for, since the fonts are those of one Mac.
//!
//!     cargo test --release -p breengel-system --test core_text -- --ignored --nocapture
//!
//! `ONLY` picks tests by a part of a font's file or a script, `SHOW` prints so many differences of each, and `FONTS` is a folder of more fonts.
//! With `MADE` the words are made of any letters and signs of a script, which no language may have,
//! and `WORDS` gives some by their characters, as `5e9,5c1+5d0`.
#![cfg(target_os = "macos")]

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::{c_char, c_void};

use libshape::path::{Outlines, Path, Step};
use libshape::{Face, Glyph, Plan, Script};

type Ref = *const c_void;

#[repr(C)]
#[derive(Clone, Copy, Default, Debug)]
struct Point {
    x: f64,
    y: f64,
}
#[repr(C)]
#[derive(Clone, Copy)]
struct Area([Point; 2]);

#[repr(C)]
#[derive(Clone, Copy)]
struct Span {
    at: isize,
    len: isize,
}

#[link(name = "CoreText", kind = "framework")]
unsafe extern "C" {
    static kCTFontAttributeName: Ref;
    static kCTFontCascadeListAttribute: Ref;
    static kCTFontOpticalSizeAttribute: Ref;
    static kCTLanguageAttributeName: Ref;
    static kCTTrackingAttributeName: Ref;
    fn CTFontManagerCreateFontDescriptorsFromURL(url: Ref) -> Ref;
    fn CTFontDescriptorCreateWithAttributes(attributes: Ref) -> Ref;
    fn CTFontDescriptorCreateCopyWithAttributes(descriptor: Ref, attributes: Ref) -> Ref;
    fn CTFontCreateWithFontDescriptor(descriptor: Ref, size: f64, matrix: Ref) -> Ref;
    fn CTFontCopyPostScriptName(font: Ref) -> Ref;
    fn CTFontCreateCopyWithAttributes(font: Ref, size: f64, matrix: Ref, attributes: Ref) -> Ref;
    fn CTFontGetUnitsPerEm(font: Ref) -> u32;
    fn CTFontCreatePathForGlyph(font: Ref, glyph: u16, matrix: Ref) -> Ref;
    fn CTLineCreateWithAttributedString(text: Ref) -> Ref;
    fn CTLineDraw(line: Ref, to: Ref);
    fn CTLineGetGlyphRuns(line: Ref) -> Ref;
    fn CTLineGetTypographicBounds(line: Ref, up: *mut f64, down: *mut f64, lead: *mut f64) -> f64;
    fn CTRunGetGlyphCount(run: Ref) -> isize;
    fn CTRunGetGlyphs(run: Ref, range: Span, out: *mut u16);
    fn CTRunGetPositions(run: Ref, range: Span, out: *mut Point);
    fn CTRunGetAttributes(run: Ref) -> Ref;
}
#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGPathApply(path: Ref, to: *mut c_void, each: extern "C" fn(*mut c_void, *const Element));
    static kCGColorSpaceSRGB: Ref;
    fn CGColorSpaceCreateWithName(name: Ref) -> Ref;
    fn CGBitmapContextCreate(data: *mut c_void, w: usize, h: usize, bits: usize, stride: usize, space: Ref, info: u32) -> Ref;
    fn CGContextSetRGBFillColor(c: Ref, r: f64, g: f64, b: f64, a: f64);
    fn CGContextFillRect(c: Ref, rect: Area);
    fn CGContextSetTextPosition(c: Ref, x: f64, y: f64);
    fn CGContextSetShouldSmoothFonts(c: Ref, smooth: bool);
    fn CGContextSetShouldSubpixelPositionFonts(c: Ref, yes: bool);
    fn CGContextSetShouldSubpixelQuantizeFonts(c: Ref, yes: bool);
    fn CGContextFlush(c: Ref);
}
#[repr(C)]
struct Element {
    kind: i32,
    points: *const Point,
}
#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    static kCFTypeDictionaryKeyCallBacks: c_void;
    static kCFTypeDictionaryValueCallBacks: c_void;
    static kCFTypeArrayCallBacks: c_void;
    static kCFLocaleLanguageCodeKey: Ref;
    static kCFLocaleCountryCodeKey: Ref;
    static kCFLocaleScriptCodeKey: Ref;
    static kCFLocaleCurrencyCodeKey: Ref;
    fn CFRelease(it: Ref);
    fn CFStringCreateWithBytes(_: Ref, bytes: *const u8, len: isize, encoding: u32, external: u8) -> Ref;
    fn CFStringGetCString(s: Ref, to: *mut c_char, size: isize, encoding: u32) -> u8;
    fn CFURLCreateFromFileSystemRepresentation(_: Ref, bytes: *const u8, len: isize, folder: u8) -> Ref;
    fn CFArrayGetCount(a: Ref) -> isize;
    fn CFArrayGetValueAtIndex(a: Ref, i: isize) -> Ref;
    fn CFArrayCreate(_: Ref, values: *const Ref, count: isize, calls: Ref) -> Ref;
    fn CFDictionaryCreate(_: Ref, keys: *const Ref, values: *const Ref, count: isize, k: Ref, v: Ref) -> Ref;
    fn CFDictionaryGetValue(d: Ref, key: Ref) -> Ref;
    fn CFNumberCreate(_: Ref, kind: isize, value: *const c_void) -> Ref;
    fn CFAttributedStringCreate(_: Ref, s: Ref, attributes: Ref) -> Ref;
    fn CFLocaleCreate(_: Ref, name: Ref) -> Ref;
    fn CFLocaleCopyDisplayNameForPropertyValue(locale: Ref, key: Ref, value: Ref) -> Ref;
    fn CFLocaleCopyISOLanguageCodes() -> Ref;
    fn CFLocaleCopyISOCountryCodes() -> Ref;
    fn CFLocaleCopyISOCurrencyCodes() -> Ref;
}
const UTF8: u32 = 0x0800_0100;

fn string(s: &str) -> Ref {
    // SAFETY: the bytes are there for as long as the call.
    unsafe { CFStringCreateWithBytes(std::ptr::null(), s.as_ptr(), s.len() as isize, UTF8, 0) }
}
fn text(s: Ref) -> String {
    let mut buffer = vec![0u8; 4096];
    // SAFETY: a string of Core Foundation, and a buffer of the size that is given.
    if s.is_null() || unsafe { CFStringGetCString(s, buffer.as_mut_ptr().cast(), 4096, UTF8) } == 0 { return String::new(); }
    buffer.truncate(buffer.iter().position(|&b| b == 0).unwrap_or(0));
    String::from_utf8(buffer).unwrap_or_default()
}
fn release(it: Ref) {
    // SAFETY: each caller owns what it gives.
    if !it.is_null() { unsafe { CFRelease(it) } }
}
fn dictionary(pairs: &[(Ref, Ref)]) -> Ref {
    let (keys, values): (Vec<Ref>, Vec<Ref>) = pairs.iter().copied().unzip();
    // SAFETY: both lists have the count that is given, of objects.
    unsafe { CFDictionaryCreate(std::ptr::null(), keys.as_ptr(), values.as_ptr(), keys.len() as isize, &raw const kCFTypeDictionaryKeyCallBacks, &raw const kCFTypeDictionaryValueCallBacks) }
}

/// The words of a language that are in one script.
fn words(language: &str, script: Script) -> Vec<String> {
    let mut all = BTreeSet::new();
    // SAFETY: functions of Core Foundation with objects of their kinds.
    unsafe {
        let locale = CFLocaleCreate(std::ptr::null(), string(language));
        for (codes, key) in [(CFLocaleCopyISOLanguageCodes(), kCFLocaleLanguageCodeKey), (CFLocaleCopyISOCountryCodes(), kCFLocaleCountryCodeKey), (CFLocaleCopyISOCurrencyCodes(), kCFLocaleCurrencyCodeKey)] {
            for i in 0..CFArrayGetCount(codes) {
                let name = CFLocaleCopyDisplayNameForPropertyValue(locale, key, CFArrayGetValueAtIndex(codes, i));
                add(&text(name), script, &mut all);
                release(name);
            }
        }
        for code in ["Arab", "Armn", "Beng", "Cyrl", "Deva", "Ethi", "Geor", "Grek", "Gujr", "Guru", "Hang", "Hani", "Hans", "Hant", "Hebr", "Hira", "Jpan", "Kana", "Khmr", "Knda", "Laoo", "Latn", "Mlym", "Mong", "Mymr", "Orya", "Sinh", "Taml", "Telu", "Thaa", "Thai", "Tibt"] {
            let name = CFLocaleCopyDisplayNameForPropertyValue(locale, kCFLocaleScriptCodeKey, string(code));
            add(&text(name), script, &mut all);
            release(name);
        }
    }
    all.into_iter().collect()
}
/// Words made of the letters of a script with its signs on some of them, for scripts in which macOS has no names.
fn made(script: Script) -> Vec<String> {
    let of = |kinds: &[u8]| -> Vec<char> { ('\u{80}'..='\u{1ffff}').filter(|&c| Script::of(c) == script && kinds.contains(&libshape::category(c))).collect() };
    let (letters, signs) = (of(b"o"), of(b"mM"));
    let mut seed = 0x2545_f491_4f6c_dd1du64;
    let mut next = |n: usize| { seed ^= seed << 13; seed ^= seed >> 7; seed ^= seed << 17; (seed >> 20) as usize % n.max(1) };
    if letters.is_empty() { return Vec::new(); }
    (0..1500).map(|_| {
        let mut word = String::new();
        for _ in 0..=next(3) {
            word.push(letters[next(letters.len())]);
            if !signs.is_empty() && next(4) > 0 { word.push(signs[next(signs.len())]); }
        }
        word
    }).collect()
}
fn add(name: &str, script: Script, all: &mut BTreeSet<String>) {
    for word in name.split(|c: char| c.is_whitespace() || "()[],;:/«»“”\"".contains(c)) {
        let of = |c: char| Script::of(c);
        if word.chars().any(|c| of(c) == script) && word.chars().all(|c| of(c) == script || of(c).is_shared()) && !word.contains(|c: char| c.is_numeric() || c == '-') { all.insert(word.into()); }
    }
}

struct Font {
    font: Ref,
    em: f64,
}
/// The fonts of a file as Core Text has them, by their PostScript names, at a size of one point for each unit.
fn core_fonts(file: &str) -> BTreeMap<String, Font> {
    let mut all = BTreeMap::new();
    // SAFETY: functions of Core Text with objects of their kinds.
    unsafe {
        let url = CFURLCreateFromFileSystemRepresentation(std::ptr::null(), file.as_ptr(), file.len() as isize, 0);
        let list = CTFontManagerCreateFontDescriptorsFromURL(url);
        if list.is_null() { return all; }
        let none = CFArrayCreate(std::ptr::null(), std::ptr::null(), 0, &raw const kCFTypeArrayCallBacks);
        for i in 0..CFArrayGetCount(list) {
            let d = CTFontDescriptorCreateCopyWithAttributes(CFArrayGetValueAtIndex(list, i), dictionary(&[(kCTFontCascadeListAttribute, none), (kCTFontOpticalSizeAttribute, string("none"))]));
            let small = CTFontCreateWithFontDescriptor(d, 12.0, std::ptr::null());
            let em = f64::from(CTFontGetUnitsPerEm(small));
            let font = CTFontCreateWithFontDescriptor(d, em, std::ptr::null());
            all.entry(text(CTFontCopyPostScriptName(font))).or_insert(Font { font, em });
        }
    }
    all
}

/// A name of a font, by its number: 6 is the PostScript name.
fn name(face: &Face, which: u16) -> Option<String> {
    let t = face.raw(b"name")?;
    let u16 = |at: usize| t.get(at..at + 2).map(|b| u16::from_be_bytes([b[0], b[1]]));
    let store = usize::from(u16(4)?);
    (0..usize::from(u16(2)?)).map(|i| 6 + i * 12).filter(|&r| u16(r + 6) == Some(which)).find_map(|r| {
        let (platform, len, at) = (u16(r)?, usize::from(u16(r + 8)?), usize::from(u16(r + 10)?));
        let b = t.get(store + at..store + at + len)?;
        Some(if platform == 1 { b.iter().map(|&b| char::from(b)).collect() } else { b.chunks_exact(2).map(|c| char::from(c[1])).collect() })
    })
}

/// The glyphs of a line of Core Text in their places, and its width. `None` is a line for which it took another font.
fn core_line(font: &Font, word: &str, language: &str) -> Option<(Vec<(u16, f64, f64)>, f64)> {
    let mut all = Vec::new();
    // SAFETY: functions of Core Text with objects of their kinds, and lists of the counts that are asked for.
    unsafe {
        let zero = 0i32;
        let zero = CFNumberCreate(std::ptr::null(), 3, (&raw const zero).cast());
        let (s, l) = (string(word), string(language));
        let attributes = dictionary(&[(kCTFontAttributeName, font.font), (kCTLanguageAttributeName, l), (kCTTrackingAttributeName, zero)]);
        let line_text = CFAttributedStringCreate(std::ptr::null(), s, attributes);
        let line = CTLineCreateWithAttributedString(line_text);
        let runs = CTLineGetGlyphRuns(line);
        let ours = text(CTFontCopyPostScriptName(font.font));
        let mut same = true;
        for i in 0..CFArrayGetCount(runs) {
            let run = CFArrayGetValueAtIndex(runs, i);
            let n = CTRunGetGlyphCount(run) as usize;
            let (mut glyphs, mut places) = (vec![0u16; n], vec![Point::default(); n]);
            CTRunGetGlyphs(run, Span { at: 0, len: 0 }, glyphs.as_mut_ptr());
            CTRunGetPositions(run, Span { at: 0, len: 0 }, places.as_mut_ptr());
            let used = CFDictionaryGetValue(CTRunGetAttributes(run), kCTFontAttributeName);
            same &= text(CTFontCopyPostScriptName(used)) == ours;
            all.extend(glyphs.iter().zip(&places).map(|(&g, p)| (g, p.x, p.y)));
        }
        let wide = CTLineGetTypographicBounds(line, std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut());
        for it in [line, line_text, attributes, s, l, zero] { release(it); }
        same.then_some((all, wide))
    }
}

fn our_line(plan: &Plan, word: &str, track: f64) -> (Vec<(u16, f64, f64)>, f64) {
    let mut glyphs: Vec<Glyph> = Vec::new();
    plan.shape(word, &mut glyphs);
    let mut pen = 0.0;
    let all = glyphs.iter().map(|g| { let at = (g.id, pen + f64::from(g.x), f64::from(g.y)); pen += f64::from(g.advance) + if g.advance != 0.0 { track } else { 0.0 }; at }).collect();
    (all, pen)
}

/// The box of an outline and the area of its contours, each without its sign: Core Text turns some contours around.
#[derive(Debug, Clone, Copy)]
struct Shape {
    low: Point,
    high: Point,
    area: f64,
}
struct Walk {
    start: Point,
    at: Point,
    contour: Shape,
    points: usize,
    all: Shape,
}
impl Walk {
    const NONE: Shape = Shape { low: Point { x: f64::MAX, y: f64::MAX }, high: Point { x: f64::MIN, y: f64::MIN }, area: 0.0 };
    fn new() -> Self {
        Self { start: Point::default(), at: Point::default(), contour: Self::NONE, points: 0, all: Self::NONE }
    }
    fn end(&mut self, next: Point) {
        let start = self.start;
        if self.points > 1 { self.curve(&[start]); }
        self.start = next;
        // A contour of one point is where a font puts marks.
        if self.points > 1 {
            let (a, c) = (&mut self.all, &self.contour);
            a.low = Point { x: a.low.x.min(c.low.x), y: a.low.y.min(c.low.y) };
            a.high = Point { x: a.high.x.max(c.high.x), y: a.high.y.max(c.high.y) };
            a.area += c.area.abs();
        }
        (self.at, self.contour, self.points) = (next, Shape { low: next, high: next, area: 0.0 }, 1);
    }
    /// The area beside a line, a curve of second, or of third degree, by Green's theorem with Gauss's points.
    fn curve(&mut self, p: &[Point]) {
        let mut all = [self.at; 4];
        all[1..=p.len()].copy_from_slice(p);
        let n = p.len();
        const GAUSS: [(f64, f64); 3] = [(0.112_701_665_379_258_3, 5.0 / 18.0), (0.5, 8.0 / 18.0), (0.887_298_334_620_741_7, 5.0 / 18.0)];
        for (t, w) in GAUSS {
            let mut level = all;
            for k in (2..=n).rev() {
                for i in 0..k { level[i] = mix(level[i], level[i + 1], t); }
            }
            let here = mix(level[0], level[1], t);
            self.contour.area += w * n as f64 * (here.x * (level[1].y - level[0].y) - here.y * (level[1].x - level[0].x)) / 2.0;
        }
        for q in p {
            let c = &mut self.contour;
            c.low = Point { x: c.low.x.min(q.x), y: c.low.y.min(q.y) };
            c.high = Point { x: c.high.x.max(q.x), y: c.high.y.max(q.y) };
        }
        self.points += n;
        self.at = all[n];
    }
    fn shape(mut self) -> Option<Shape> {
        self.end(Point::default());
        (self.all.low.x <= self.all.high.x).then_some(self.all)
    }
}
fn mix(a: Point, b: Point, t: f64) -> Point {
    Point { x: a.x + (b.x - a.x) * t, y: a.y + (b.y - a.y) * t }
}
extern "C" fn element(to: *mut c_void, e: *const Element) {
    // SAFETY: Core Graphics gives back the pointer that `core_shape` gave, and an element with the points of its kind.
    unsafe {
        let (walk, e) = (&mut *to.cast::<Walk>(), &*e);
        match e.kind {
            0 => walk.end(*e.points),
            1..=3 => walk.curve(std::slice::from_raw_parts(e.points, e.kind as usize)),
            _ => {}
        }
    }
}
fn core_shape(font: &Font, glyph: u16) -> Option<Shape> {
    // SAFETY: as above.
    unsafe {
        let path = CTFontCreatePathForGlyph(font.font, glyph, std::ptr::null());
        if path.is_null() { return None; }
        let mut walk = Walk::new();
        CGPathApply(path, (&raw mut walk).cast(), element);
        release(path);
        walk.shape()
    }
}
fn our_shape(face: &Face, glyph: u16) -> Option<Shape> {
    let mut path = Path::new();
    face.outline(glyph.into(), &mut path).ok()?;
    let mut walk = Walk::new();
    let p = |p: [f32; 2]| Point { x: p[0].into(), y: p[1].into() };
    for &v in &path.steps {
        match v {
            Step::Move(a) => walk.end(p(a)),
            Step::Line(a) => walk.curve(&[p(a)]),
            Step::Quad(a, b) => walk.curve(&[p(a), p(b)]),
            Step::Cubic(a, b, c) => walk.curve(&[p(a), p(b), p(c)]),
            Step::Close => {}
        }
    }
    walk.shape()
}

const TESTS: &[(&str, &[&str], &[&str])] = &[
    ("Deva", &["hi", "mr", "ne"], &["Kohinoor.ttc", "ITFDevanagari.ttc", "Shree714.ttc", "Devanagari Sangam MN.ttc", "DevanagariMT.ttc"]),
    ("Beng", &["bn", "as"], &["KohinoorBangla.ttc", "SFIndia.ttc", "Bangla MN.ttc", "Bangla Sangam MN.ttc"]),
    ("Guru", &["pa"], &["MuktaMahee.ttc", "Gurmukhi MN.ttc", "Gurmukhi Sangam MN.ttc"]),
    ("Gujr", &["gu"], &["KohinoorGujarati.ttc", "Gujarati Sangam MN.ttc", "GujaratiMT.ttc"]),
    ("Orya", &["or"], &["NotoSansOriya.ttc", "Oriya MN.ttc", "Oriya Sangam MN.ttc"]),
    ("Taml", &["ta"], &["Tamil MN.ttc", "Tamil Sangam MN.ttc", "InaiMathi-MN.ttc"]),
    ("Telu", &["te"], &["KohinoorTelugu.ttc", "Telugu MN.ttc", "Telugu Sangam MN.ttc"]),
    ("Knda", &["kn"], &["NotoSansKannada.ttc", "Kannada MN.ttc", "Kannada Sangam MN.ttc"]),
    ("Mlym", &["ml"], &["Malayalam MN.ttc", "Malayalam Sangam MN.ttc", "SamaMalayalam", "BalooChettanMalayalam"]),
    ("Sinh", &["si"], &["Sinhala MN.ttc", "Sinhala Sangam MN.ttc"]),
    ("Khmr", &["km"], &["Khmer MN.ttc", "Khmer Sangam MN.ttf"]),
    ("Laoo", &["lo"], &["Lao MN.ttc", "Lao Sangam MN.ttf"]),
    ("Thai", &["th"], &["ThonburiUI.ttc", "SukhumvitSet.ttc", "Thonburi.ttc", "Ayuthaya.ttf", "Krungthep.ttf", "Sathu.ttf", "Silom.ttf", "Tahoma.ttf"]),
    ("Mymr", &["my"], &["NotoSansMyanmar.ttc", "NotoSerifMyanmar.ttc", "Myanmar MN.ttc", "Myanmar Sangam MN.ttc"]),
    ("Tibt", &["bo", "dz"], &["Kailasa.ttc", "Kokonor.ttf"]),
    ("Arab", &["ar", "fa", "ur", "ps", "ug", "ckb", "sd"], &["SFArabic.ttf", "SFArabicRounded.ttf", "NotoNastaliq.ttc", "DecoTypeNastaleeqUrdu.ttc", "GeezaPro.ttc", "Arial.ttf", "Times New Roman.ttf", "Tahoma.ttf", "Al Nile.ttc", "Baghdad.ttc", "Damascus.ttc", "AlBayan.ttc", "Mishafi.ttf", "DecoTypeNaskh.ttc", "Diwan Kufi.ttc", "KufiStandardGK.ttc"]),
    ("Hebr", &["he", "yi"], &["SFHebrew.ttf", "ArialHB.ttc", "Arial.ttf", "Times New Roman.ttf", "NewPeninimMT.ttc", "Raanana.ttc", "Corsiva.ttc", "SFHebrewRounded.ttf"]),
    ("Syrc", &["syr"], &["NotoSansSyriac"]),
    ("Nkoo", &["nqo"], &["NotoSansNKo-Regular.ttf", "NotoSansNKo"]),
    ("Adlm", &["ff_Adlm"], &["NotoSansAdlam"]),
    ("Rohg", &["rhg_Rohg"], &["NotoSansHanifiRohingya"]),
    ("Cakm", &["ccp"], &["NotoSansChakma"]),
    ("Mtei", &["mni_Mtei"], &["NotoSansMeeteiMayek"]),
    ("Olck", &["sat"], &["NotoSansOlChiki"]),
    ("Java", &[], &["NotoSansJavanese"]),
    ("Bali", &[], &["NotoSerifBalinese"]),
    ("Cham", &[], &["NotoSansCham"]),
    ("Sund", &[], &["NotoSansSundanese"]),
    ("Bugi", &[], &["NotoSansBuginese"]),
    ("Lepc", &[], &["NotoSansLepcha"]),
    ("Limb", &[], &["NotoSansLimbu"]),
    ("Tavt", &[], &["NotoSansTaiViet"]),
    ("Lana", &[], &["NotoSansTaiTham"]),
    ("Newa", &[], &["NotoSansNewa"]),
    ("Tirh", &[], &["NotoSansTirhuta"]),
    ("Modi", &[], &["NotoSansModi"]),
    ("Sind", &[], &["NotoSansKhudawadi"]),
    ("Khoj", &[], &["NotoSansKhojki"]),
    ("Shrd", &[], &["NotoSansSharada"]),
    ("Sidd", &[], &["NotoSansSiddham"]),
    ("Saur", &[], &["NotoSansSaurashtra"]),
    ("Rjng", &[], &["NotoSansRejang"]),
    ("Tglg", &[], &["NotoSansTagalog"]),
    ("Buhd", &[], &["NotoSansBuhid"]),
    ("Hano", &[], &["NotoSansHanunoo"]),
    ("Batk", &[], &["NotoSansBatak"]),
    ("Kthi", &[], &["NotoSansKaithi"]),
    ("Takr", &[], &["NotoSansTakri"]),
    ("Sylo", &[], &["NotoSansSylotiNagri"]),
    ("Mand", &[], &["NotoSansMandaic"]),
    ("Mani", &[], &["NotoSansManichaean"]),
    ("Phag", &[], &["NotoSansPhagsPa"]),
    ("Mong", &[], &["NotoSansMongolian"]),
    ("Thaa", &[], &["NotoSansThaana"]),
    ("Gong", &[], &["NotoSansGunjalaGondi"]),
    ("Gonm", &[], &["NotoSansMasaramGondi"]),
    ("Ahom", &[], &["NotoSerifAhom"]),
    ("Marc", &[], &["NotoSansMarchen"]),
    ("Bhks", &[], &["NotoSansBhaiksuki"]),
    ("Khar", &[], &["NotoSansKharoshthi"]),
    ("Kali", &[], &["NotoSansKayahLi"]),
    ("Tfng", &[], &["NotoSansTifinagh"]),
    ("Hmnp", &[], &["NotoSerifNyiakeng"]),
    ("Wcho", &[], &["NotoSansWancho"]),
    ("Yezi", &[], &["NotoSerifYezidi"]),
    ("Ethi", &["am", "ti"], &["Kefa.ttc", "NotoSerifEthiopic.ttc", "KefaIII.ttf"]),
    ("Geor", &["ka"], &["SFGeorgian.ttf", "NotoSansGeorgian.ttc"]),
    ("Armn", &["hy"], &["SFArmenian.ttf", "NotoSansArmenian.ttc", "Mshtakan.ttc"]),
    ("Cher", &["chr"], &["Galvji.ttc", "PlantagenetCherokee.ttf"]),
    ("Hang", &["ko"], &["AppleSDGothicNeo.ttc", "AppleGothic.ttf"]),
    ("Hani", &["zh_Hans", "ja"], &["Hiragino Sans GB.ttc", "ヒラギノ角ゴシック W3.ttc", "PingFang.ttc", "STHeiti Light.ttc"]),
    ("Latn", &["vi", "de", "pl", "yo"], &["SFNS.ttf", "NewYork.ttf", "Avenir Next.ttc", "HelveticaNeue.ttc", "Helvetica.ttc", "Times New Roman.ttf", "Arial.ttf", "Georgia.ttf", "Palatino.ttc", "Hoefler Text.ttc"]),
    ("Cyrl", &["ru", "uk", "mn"], &["SFNS.ttf", "NewYork.ttf", "HelveticaNeue.ttc"]),
    ("Grek", &["el"], &["SFNS.ttf", "HelveticaNeue.ttc", "Times New Roman.ttf"]),
];

fn files() -> Vec<String> {
    let mut all = Vec::new();
    let mut folders: Vec<std::path::PathBuf> = vec!["/System/Library/Fonts".into(), "/Library/Fonts".into(), "/System/Library/AssetsV2/com_apple_MobileAsset_Font7".into(), "/System/Library/AssetsV2/com_apple_MobileAsset_Font8".into()];
    folders.extend(std::env::var_os("FONTS").map(Into::into));
    while let Some(f) = folders.pop() {
        for e in std::fs::read_dir(f).into_iter().flatten().flatten() {
            let p = e.path();
            if p.is_dir() { folders.push(p) } else if p.extension().is_some_and(|e| e == "ttc" || e == "ttf" || e == "otf") { all.push(p.to_string_lossy().into_owned()); }
        }
    }
    all.sort();
    all
}

#[test]
#[ignore = "the fonts are those of one Mac"]
fn as_core_text_has_it() {
    let only = std::env::var("ONLY").unwrap_or_default();
    let show: usize = std::env::var("SHOW").ok().and_then(|s| s.parse().ok()).unwrap_or(0);
    let files = files();
    println!("{:<5} {:<34} {:>6} {:>6} {:>7} {:>7} {:>9} {:>9}", "", "font", "words", "same", "width", "other", "outlines", "same");
    for (script_name, languages, fonts) in TESTS {
        let tag: [u8; 4] = script_name.as_bytes().try_into().unwrap();
        let script = Script::named(&tag).unwrap();
        let mut list: Option<Vec<(String, &str)>> = None;
        for font_name in *fonts {
            if !format!("{script_name}/{font_name}").contains(&only) { continue; }
            let Some(file) = files.iter().find(|f| f.rsplit('/').next().unwrap().starts_with(font_name)) else { println!("{script_name:<5} {font_name:<34} not here"); continue };
            let list = list.get_or_insert_with(|| {
                if let Ok(words) = std::env::var("WORDS") { return words.split('+').map(|w| (w.split(',').filter_map(|c| char::from_u32(u32::from_str_radix(c, 16).ok()?)).collect(), languages.first().copied().unwrap_or("en"))).collect(); }
                if languages.is_empty() || std::env::var_os("MADE").is_some() { return made(script).into_iter().map(|w| (w, "en")).collect(); }
                let mut seen = BTreeSet::new();
                languages.iter().flat_map(|l| words(l, script).into_iter().map(move |w| (w, *l))).filter(|w| seen.insert(w.0.clone())).collect()
            });
            let data: std::sync::Arc<[u8]> = std::fs::read(file).unwrap().into();
            let core = core_fonts(file);
            // The first face of the file that has the script.
            let sample = list.first().and_then(|w| w.0.chars().find(|&c| Script::of(c) == script)).unwrap_or('?');
            let found = (0..Face::count(&data)).filter_map(|i| Face::parse(data.clone(), i).ok()).filter(|f| f.glyph(sample).is_some()).find_map(|f| { let c = core.get(&name(&f, 6)?)?; Some((f, c)) });
            let Some((face, font)) = found else { println!("{script_name:<5} {font_name:<34} no face for both, of {:?}", core.keys().take(3).collect::<Vec<_>>()); continue };
            // Core Text opens a variable font at its default. One that is varied by the size of its text is tracked for that size.
            let track = face.axes().iter().find(|a| a.tag == *b"opsz").map_or(0.0, |a| f64::from(face.tracking(a.normal)));
            assert_eq!(f64::from(face.units()), font.em);
            let mut plans: BTreeMap<&str, Plan> = BTreeMap::new();
            let (mut same, mut wide, mut other, mut shown) = (0, 0, 0, 0);
            let mut used = BTreeSet::new();
            let close = |a: f64, b: f64| (a - b).abs() <= 1.01;
            for (word, language) in list.iter() {
                let Some((theirs, their_width)) = core_line(font, word, &language.replace('_', "-")) else { other += 1; continue };
                let plan = plans.entry(language).or_insert_with(|| Plan::new(&face, script, libshape::language(language), script.is_right_to_left(), &[]));
                let (ours, width) = our_line(plan, word, track);
                let clean = |all: &[(u16, f64, f64)]| {
                    let mut all: Vec<_> = all.iter().copied().filter(|g| g.0 != 0xffff && (g.0 == 0 || face.bounds(g.0).is_some())).collect();
                    all.sort_by(|a, b| (a.0, a.1).partial_cmp(&(b.0, b.1)).unwrap());
                    all
                };
                let (a, b) = (clean(&ours), clean(&theirs));
                used.extend(b.iter().map(|g| g.0));
                let alike = a.len() == b.len() && a.iter().zip(&b).all(|(a, b)| a.0 == b.0 && close(a.1, b.1) && close(a.2, b.2));
                let width_alike = close(width, their_width);
                if width_alike { wide += 1; }
                if alike && width_alike { same += 1; } else if shown < show {
                    shown += 1;
                    println!("  {word} {:?} ({language})\n    ours   {ours:.0?} {width:.0}\n    theirs {theirs:.0?} {their_width:.0}", word.chars().map(|c| format!("{:04x}", u32::from(c))).collect::<Vec<_>>().join(" "));
                }
            }
            let (mut shapes, mut bad) = (0, 0);
            for &g in used.iter() {
                shapes += 1;
                let good = match (our_shape(&face, g), core_shape(font, g)) {
                    (None, None) => true,
                    (Some(a), Some(b)) => close(a.low.x, b.low.x) && close(a.low.y, b.low.y) && close(a.high.x, b.high.x) && close(a.high.y, b.high.y) && (a.area - b.area).abs() <= 0.002 * b.area + 200.0,
                    _ => false,
                };
                if !good {
                    bad += 1;
                    if bad <= show { println!("  glyph {g}: ours {:?}\n    theirs {:?}", our_shape(&face, g), core_shape(font, g)); }
                }
            }
            let n = list.len() - other;
            println!("{script_name:<5} {font_name:<34} {n:>6} {:>5.1}% {:>6.1}% {other:>7} {shapes:>9} {:>8.1}%", 100.0 * same as f64 / n.max(1) as f64, 100.0 * wide as f64 / n.max(1) as f64, 100.0 * (shapes - bad) as f64 / shapes.max(1) as f64);
        }
    }
}

/// What is drawn for the eye: a script, a language, a font, and a text.
const SHEET: &[(&str, &str, &str, &str)] = &[
    ("Latn", "en", "SFNS.ttf", "Affinity of office files, AVATAR To"),
    ("Latn", "vi", "Times New Roman.ttf", "Tiếng Việt đẹp, Ünïcödé fi"),
    ("Arab", "ar", "GeezaPro.ttc", "السلام عليكم ورحمة الله"),
    ("Arab", "ur", "NotoNastaliq.ttc", "اردو زبان کی تحریر"),
    ("Hebr", "he", "ArialHB.ttc", "שָׁלוֹם עֲלֵיכֶם"),
    ("Deva", "hi", "Kohinoor.ttc", "क्षत्रिय हिन्दी र्कि श्री"),
    ("Beng", "bn", "KohinoorBangla.ttc", "বাংলা ভাষা র্ক্ষো"),
    ("Taml", "ta", "Tamil MN.ttc", "தமிழ் மொழி கொளகௌ"),
    ("Telu", "te", "KohinoorTelugu.ttc", "తెలుగు క్ష్మీ స్ట్రే"),
    ("Thai", "th", "Thonburi.ttc", "ภาษาไทย น้ำ ปู่ ที่นี่"),
    ("Laoo", "lo", "Lao Sangam MN.ttf", "ພາສາລາວ ນ້ຳ"),
    ("Khmr", "km", "Khmer Sangam MN.ttf", "ភាសាខ្មែរ ស្ត្រី"),
    ("Mymr", "my", "NotoSansMyanmar.ttc", "မြန်မာဘာသာ က္ကျွှော်"),
    ("Tibt", "bo", "Kailasa.ttc", "བོད་སྐད་རྒྱུ"),
    ("Hani", "zh", "Hiragino Sans GB.ttc", "中文字体，日本語"),
    ("Hang", "ko", "AppleSDGothicNeo.ttc", "한국어 글꼴 각"),
    ("Zyyy", "en", "Apple Color Emoji.ttc", "😀👩‍👩‍👧‍👦🇫🇷👍🏽❤️🧑‍🚀"),
];

/// The same words drawn by `libgfx` and by Core Text, in rows one under the other. `SHEET` names a file to write them to.
#[test]
#[ignore = "it needs the fonts of a Mac, and a graphics device"]
fn words_look_as_core_text_draws_them() {
    use libgfx::{color::Color, glyphs, paint::Rgba, surface::{Format, Surface}};
    const W: usize = 760;
    const H: usize = 64;
    let files = files();
    let (mut sheet, mut far) = (Vec::new(), Vec::new());
    for &(script, language, file, words) in SHEET {
        let Some(path) = files.iter().find(|f| f.ends_with(&format!("/{file}"))) else { println!("{file} is not here"); continue };
        let data: std::sync::Arc<[u8]> = std::fs::read(path).unwrap().into();
        let theirs = core_fonts(path);
        let Some((face, font)) = (0..Face::count(&data)).filter_map(|i| Face::parse(data.clone(), i).ok()).find_map(|f| name(&f, 6).and_then(|n| theirs.get(&n)).map(|t| (f, t))) else { println!("no face of {file}"); continue };
        let size = 30.0f64;
        let script = Script::named(script.as_bytes().try_into().unwrap()).unwrap();
        // A font that is varied by the size of its text is so for the size that is asked for.
        let face = if face.axes().iter().any(|a| a.tag == *b"opsz") { face.varied(&[(*b"opsz", size as f32)]) } else { face };
        let plan = Plan::new(&face, script, libshape::language(language), script.is_right_to_left(), &[]);
        let (ours, _) = our_line(&plan, words, f64::from(face.tracking(size as f32)));
        let by = size / font.em;
        let places: Vec<glyphs::Glyph> = ours.iter().map(|&(id, x, y)| glyphs::Glyph { id: id.into(), x: (10.0 + x * by) as f32, y: (44.0 - y * by) as f32 }).collect();
        let mut s = Surface::new(W, H, Format::BGRX).unwrap();
        s.clear(Color::rgb(255, 255, 255));
        glyphs::draw_glyphs(&mut s, &face, size as f32, &places, Rgba::new(0, 0, 0, 255));
        assert_eq!(s.error(), None);
        let mut mine = vec![0u8; W * H * 4];
        s.read(&mut mine, W * 4).unwrap();

        let mut drawn = vec![0u8; W * H * 4];
        // SAFETY: functions of Core Graphics and Core Text with objects of their kinds, and a buffer that outlives the context.
        unsafe {
            let space = CGColorSpaceCreateWithName(kCGColorSpaceSRGB);
            let c = CGBitmapContextCreate(drawn.as_mut_ptr().cast(), W, H, 8, W * 4, space, 2 | 2 << 12);
            CGContextSetRGBFillColor(c, 1.0, 1.0, 1.0, 1.0);
            CGContextFillRect(c, Area([Point::default(), Point { x: W as f64, y: H as f64 }]));
            CGContextSetRGBFillColor(c, 0.0, 0.0, 0.0, 1.0);
            CGContextSetShouldSmoothFonts(c, false);
            CGContextSetShouldSubpixelPositionFonts(c, true);
            CGContextSetShouldSubpixelQuantizeFonts(c, false);
            let auto = CTFontDescriptorCreateWithAttributes(dictionary(&[(kCTFontOpticalSizeAttribute, string("auto"))]));
            let small = CTFontCreateCopyWithAttributes(font.font, size, std::ptr::null(), auto);
            let (t, l) = (string(words), string(language));
            let attributes = dictionary(&[(kCTFontAttributeName, small), (kCTLanguageAttributeName, l)]);
            let line_text = CFAttributedStringCreate(std::ptr::null(), t, attributes);
            let line = CTLineCreateWithAttributedString(line_text);
            CGContextSetTextPosition(c, 10.0, (H - 44) as f64);
            CTLineDraw(line, c);
            CGContextFlush(c);
            for it in [line, line_text, attributes, t, l, small, c, space] { release(it); }
        }
        let (mut off, mut ink) = (0.0, 0.0);
        for (a, b) in mine.chunks_exact(4).zip(drawn.chunks_exact(4)) {
            for k in 0..3 {
                off += (f64::from(a[k]) - f64::from(b[k])).abs();
                ink += 255.0 - f64::from(b[k]);
            }
        }
        println!("{file}: the difference is {:.1}% of the ink", 100.0 * off / ink);
        if off / ink > 0.12 { far.push(file); }
        sheet.extend(mine);
        sheet.extend(drawn);
    }
    if let Some(to) = std::env::var_os("SHEET") {
        let rgb: Vec<u8> = sheet.chunks_exact(4).flat_map(|p| [p[2], p[1], p[0]]).collect();
        std::fs::write(to, libimg::bmp::encode_bmp_24(W as u32, (sheet.len() / 4 / W) as u32, &rgb)).unwrap();
    }
    assert!(far.is_empty(), "too far from Core Text: {far:?}");
}
