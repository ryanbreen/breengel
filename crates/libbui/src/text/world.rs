//! Text that needs more than one glyph of the widgets' fonts for each character: letters that neither font has, as Chinese
//! ones, scripts whose letters join, stack, or run from right to left, and emoji made of several characters.
//!
//! The system says which of its fonts has a letter, `libshape` lays out the stretch, and `libgfx::glyphs` draws it on the
//! baseline of the text around it. Everything else stays as it was: `text` comes here only when `is_needed`.
use alloc::{borrow::ToOwned, collections::BTreeMap, string::String, sync::Arc, vec::Vec};
use core::ops::Range;
use breengel_system::fonts::{self, FontFile};
use libgfx::{color::Color, glyphs, surface::Surface};
use libshape::{category, path::{Outlines, Path}, reorder, Face, Levels, Plan, Script};

/// The most fonts, plans, characters, and lines that are kept. Past these they are found again.
const FACES: usize = 64;
const PLANS: usize = 64;
const KNOWN: usize = 1 << 16;
const LINES: usize = 1024;
/// A longer text than this is laid out each time.
const LONG: usize = 1024;

struct Loaded { file: Option<FontFile>, face: Face, scripts: Vec<Script> }

/// The fonts of the system that the texts so far needed, and the lines laid out with them.
pub(super) struct World {
    faces: Vec<Loaded>,
    /// Which has a character of a script, as a picture in color or not.
    known: BTreeMap<(char, Script, bool), Option<usize>>,
    plans: Vec<((usize, Script, bool), Arc<Plan>)>,
    lines: BTreeMap<(u32, String), Arc<Line>>,
}

/// A text on one line, in the order from left to right, in the units of its size.
pub(super) struct Line { pub width: i32, pub backward: bool, pub pieces: Vec<Piece> }
pub(super) struct Piece { pub range: Range<usize>, pub x: i32, pub width: i32, backward: bool, shaped: Option<Shaped> }
struct Shaped {
    face: Face,
    glyphs: Vec<glyphs::Glyph>,
    /// Where each group of characters begins that has glyphs of its own, and how wide it is, in the order of the text.
    clusters: Vec<(usize, f32)>,
}
impl Piece {
    /// The text that the widgets' own fonts draw.
    pub fn is_plain(&self) -> bool { self.shaped.is_none() }
    pub fn draw(&self, fb: &mut Surface, x: i32, baseline: i32, size: f32, c: Color) {
        let Some(s) = &self.shaped else { return };
        let (x, y) = ((x + self.x) as f32, baseline as f32);
        let placed: Vec<glyphs::Glyph> = s.glyphs.iter().map(|g| glyphs::Glyph { id: g.id, x: x + g.x, y: y + g.y }).collect();
        // Places are in device pixels here, as all text of the widgets has them.
        fb.push_matrix(&fb.matrix().inverse().unwrap_or_default());
        glyphs::draw_glyphs(fb, &s.face, size, &placed, c);
        fb.pop_matrix();
    }
    /// Where the character at each byte of `text` begins and ends, from the line's left side: for one that runs from right to left
    /// the second is the smaller.
    pub fn edges(&self, text: &str, prefix: &mut dyn FnMut(&str) -> i32, out: &mut Vec<(usize, i32, i32)>) {
        let part = &text[self.range.clone()];
        let at = |v: f32| if self.backward { self.x + self.width - (v + 0.5) as i32 } else { self.x + (v + 0.5) as i32 };
        let Some(s) = &self.shaped else {
            let mut from = self.x;
            for (i, c) in part.char_indices() {
                let to = self.x + prefix(&part[..i + c.len_utf8()]);
                out.push((self.range.start + i, from, to));
                from = to;
            }
            return;
        };
        let mut pen = 0.0;
        for (i, &(first, wide)) in s.clusters.iter().enumerate() {
            let end = s.clusters.get(i + 1).map_or(part.len(), |c| c.0);
            // Letters that share a glyph share its width, and a mark is where the letter under it ends.
            let wide_ones = |c: char| !matches!(category(c), b'm' | b'M' | b'c');
            let (count, mut seen) = (part[first..end].chars().filter(|&c| wide_ones(c)).count().max(1) as f32, 0.0);
            for (k, c) in part[first..end].char_indices() {
                let from = seen;
                if wide_ones(c) || k == 0 { seen = (seen + 1.0f32).min(count); }
                out.push((self.range.start + first + k, at(pen + wide * from / count), at(pen + wide * seen / count)));
            }
            pen += wide;
        }
    }
}

/// A character that one glyph of a plain font does not show.
fn is_more(c: char) -> bool {
    Script::of(c).is_complex() || matches!(c, '\u{200d}' | '\u{fe0f}' | '\u{20e3}' | '\u{1f3fb}'..='\u{1f3ff}')
}
/// Whether `text` has anything for this module, where `has` says what the widgets' own fonts have.
pub(super) fn is_needed(text: &str, mut has: impl FnMut(char) -> bool) -> bool {
    breengel_system::gpu::paints() && text.chars().any(|c| c >= '\u{300}' && (is_more(c) || !has(c)))
}

impl Default for World {
    fn default() -> Self { Self::new() }
}
impl World {
    pub const fn new() -> Self { Self { faces: Vec::new(), known: BTreeMap::new(), plans: Vec::new(), lines: BTreeMap::new() } }
    /// Forget the lines, as when the widgets' own font changed.
    pub fn forget_lines(&mut self) { self.lines.clear(); }

    /// Lay out `text` at `size`, or find it as it was laid out. `plain` measures a part of it in the widgets' own fonts. There is none
    /// when the system has no font for any of it either.
    pub fn line(&mut self, text: &str, size: f32, mut has: impl FnMut(char) -> bool, mut plain: impl FnMut(&str) -> i32) -> Option<Arc<Line>> {
        let key = (size.to_bits(), text.to_owned());
        if let Some(line) = self.lines.get(&key) { return (!line.pieces.is_empty()).then(|| line.clone()); }
        let levels = Levels::new(text, None);
        let pictures = libshape::emoji(text);
        // The stretches of one font, direction, and script, in the order of the text.
        let mut parts: Vec<(Range<usize>, u8, Script, Option<usize>)> = Vec::new();
        for run in levels.runs(text) {
            let first = parts.len();
            // A bracket or a number in a run of its own is in the font of its script's letters too, where it is mirrored.
            let shape = run.script.is_complex() || run.is_backward();
            let of_run = if shape {
                text.chars().find(|&c| Script::of(c) == run.script).and_then(|c| self.find(c, run.script, false))
            } else { None };
            let mut at = run.range.start;
            while at < run.range.end {
                let c = text[at..].chars().next()?;
                let mut end = at + c.len_utf8();
                let last = parts[first..].last().and_then(|p| p.3);
                let holds = |w: &Self, f: Option<usize>| f.filter(|&f| w.faces[f].face.glyph(c).is_some() || category(c) == b'c');
                let picture = pictures.binary_search_by(|p| p.start.cmp(&at)).ok().map(|i| &pictures[i]).filter(|p| p.len() > c.len_utf8() && p.end <= run.range.end);
                let found = if let Some(p) = picture { self.find(c, run.script, true).inspect(|_| end = p.end) } else { None };
                let face = found.or_else(|| {
                    if Script::of(c).is_shared() && (shape || !matches!(category(c), b's' | b'n' | b'p' | b'z')) {
                        // What is used with every script is in the font of the letters beside it.
                        if let Some(f) = holds(self, last.or(of_run)) { return Some(f); }
                    }
                    if shape && !Script::of(c).is_shared() || !c.is_control() && !has(c) { self.find(c, run.script, false) } else { None }
                });
                match parts[first..].last_mut() {
                    Some(p) if p.3 == face => p.0.end = end,
                    _ => parts.push((at..end, run.level, run.script, face)),
                }
                at = end;
            }
        }
        let mut line = Line { width: 0, backward: levels.paragraph(0) % 2 == 1, pieces: Vec::new() };
        if parts.iter().any(|p| p.3.is_some()) {
            // Plain text beside plain text is measured and drawn as one.
            let mut whole: Vec<(Range<usize>, u8, Script, Option<usize>)> = Vec::new();
            for p in parts {
                match whole.last_mut() {
                    Some(l) if l.3.is_none() && p.3.is_none() && l.1 == p.1 => l.0.end = p.0.end,
                    _ => whole.push(p),
                }
            }
            reorder(&mut whole, |p| p.1);
            for (range, level, script, face) in whole {
                let backward = level % 2 == 1;
                let part = &text[range.clone()];
                let (width, shaped) = match face {
                    None => (plain(part), None),
                    Some(f) => self.shape(f, script, backward, part, size),
                };
                line.pieces.push(Piece { range, x: line.width, width, backward: backward && shaped.is_some(), shaped });
                line.width = line.width.saturating_add(width);
            }
        }
        let line = Arc::new(line);
        if text.len() <= LONG {
            if self.lines.len() >= LINES { self.lines.clear(); }
            self.lines.insert(key, line.clone());
        }
        (!line.pieces.is_empty()).then_some(line)
    }

    fn shape(&mut self, face: usize, script: Script, backward: bool, text: &str, size: f32) -> (i32, Option<Shaped>) {
        let key = (face, script, backward);
        let plan = match self.plans.iter().find(|p| p.0 == key) {
            Some(p) => p.1.clone(),
            None => {
                let plan = Arc::new(Plan::new(&self.faces[face].face, script, None, backward, &[]));
                if self.plans.len() >= PLANS { self.plans.clear(); }
                self.plans.push((key, plan.clone()));
                plan
            }
        };
        let mut shaped = Vec::new();
        plan.shape(text, &mut shaped);
        let face = self.faces[face].face.clone();
        let scale = size / face.units();
        let (mut pen, mut glyphs, mut widths) = (0.0f32, Vec::with_capacity(shaped.len()), BTreeMap::new());
        for g in &shaped {
            glyphs.push(glyphs::Glyph { id: g.id.into(), x: pen + g.x * scale, y: -g.y * scale });
            pen += g.advance * scale;
            *widths.entry(g.cluster as usize).or_insert(0.0f32) += g.advance * scale;
        }
        let clusters = widths.into_iter().collect();
        ((pen + 0.5) as i32, Some(Shaped { face, glyphs, clusters }))
    }

    /// The font that shows `c` in a text of `script`, or as a picture in color.
    fn find(&mut self, c: char, script: Script, color: bool) -> Option<usize> {
        let key = (c, script, color);
        if let Some(known) = self.known.get(&key) { return *known; }
        let shows = |face: &Face| {
            let Some(glyph) = face.glyph(c).filter(|_| face.is_colored() || !color) else { return false };
            // A font may keep its outlines in a way that is not public. It is then as if it had no letters.
            face.is_colored() || matches!(category(c), b'z' | b'c') || face.outline(glyph.into(), &mut Path::new()).is_ok_and(|()| face.bounds(glyph).is_some())
        };
        let mut found = self.faces.iter().position(|l| l.scripts.contains(&script) && l.face.is_colored() == color && shows(&l.face));
        if found.is_none() {
            let mut text = String::from(c);
            if color { text.push('\u{fe0f}'); }
            for file in fonts::holding(&text) {
                if let Some(i) = self.faces.iter().position(|l| l.file.as_ref() == Some(&file)) {
                    if shows(&self.faces[i].face) { found = Some(i); break; }
                } else if let Some(face) = load(&file).filter(|f| shows(f)) {
                    found = self.keep(Some(file), face);
                    break;
                }
            }
        }
        if found.is_none() && !color {
            // The font that comes with the widgets has letters of Arabic and of Hebrew too.
            found = match self.faces.iter().position(|l| l.file.is_none()) {
                Some(i) => Some(i).filter(|&i| shows(&self.faces[i].face)),
                None => Face::parse(super::SANS, 0).ok().filter(shows).and_then(|f| self.keep(None, f)),
            };
        }
        if let Some(l) = found.and_then(|i| self.faces.get_mut(i)) {
            if !l.scripts.contains(&script) { l.scripts.push(script); }
        }
        if self.known.len() >= KNOWN { self.known.clear(); }
        self.known.insert(key, found);
        found
    }
    fn keep(&mut self, file: Option<FontFile>, face: Face) -> Option<usize> {
        if self.faces.len() >= FACES { return None; }
        self.faces.push(Loaded { file, face, scripts: Vec::new() });
        Some(self.faces.len() - 1)
    }
}

fn load(file: &FontFile) -> Option<Face> {
    let data = fonts::open(&file.path).ok()?;
    let count = Face::count((*data).as_ref());
    let mut all = (0..count).filter_map(|i| Face::over(data.clone(), i).ok());
    if file.name.is_empty() || count == 1 { return all.next(); }
    all.find(|f| f.name(6).as_deref() == Some(&*file.name))
}
