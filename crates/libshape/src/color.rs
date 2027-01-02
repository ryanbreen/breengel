//! Glyphs with colors of their own: layers of one color and graphs of paint (`COLR` and `CPAL`), and pictures (`sbix`,
//! `CBLC`, and `CBDT`).

use alloc::vec::Vec;

use libfont::color::{mode, Act, Color, Colored, Extend, Paint, Stop};
use libfont::path::{Path, Step};

use crate::data::{search, within, Budget, Data, Num};
use crate::face::{Face, COLORED};
use crate::vary;

/// How deep a graph may go, the steps that a glyph may have, and its stops.
const DEPTH: u32 = 32;
const ACTS: usize = 2048;
const STOPS: usize = 256;
/// The entry of a palette that stands for the color of the text.
const INK: u16 = 0xffff;

type Matrix = [f32; 6];
const SAME: Matrix = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0];
/// `a` after `b`.
fn times(a: &Matrix, b: &Matrix) -> Matrix {
    [
        a[0] * b[0] + a[1] * b[3], a[0] * b[1] + a[1] * b[4], a[0] * b[2] + a[1] * b[5] + a[2],
        a[3] * b[0] + a[4] * b[3], a[3] * b[1] + a[4] * b[4], a[3] * b[2] + a[4] * b[5] + a[5],
    ]
}
/// Sine and cosine of an angle in turns.
fn turn(turns: f32) -> (f32, f32) {
    let t = f64::from(turns) - (f64::from(turns) + if turns < 0.0 { -0.5 } else { 0.5 }) as i64 as f64;
    let sine = |t: f64| {
        // Within a quarter of a turn of 0.
        let t = if t > 0.25 { 0.5 - t } else if t < -0.25 { -0.5 - t } else { t };
        let x = t * core::f64::consts::TAU;
        let (y, mut term, mut sum) = (x * x, x, x);
        for n in 1..9 { // eight turns
            term *= -y / f64::from((2 * n) * (2 * n + 1));
            sum += term;
        }
        sum
    };
    (sine(t) as f32, sine(if t > 0.25 { t - 0.75 } else { t + 0.25 }) as f32)
}

impl Face {
    /// How many palettes of colors the font has.
    pub fn palettes(&self) -> u16 {
        self.table(b"CPAL", &Budget::new(1)).u16(4).unwrap_or(0)
    }
    /// The same font with another of its palettes.
    pub fn with_palette(&self, palette: u16) -> Self {
        let mut other = self.varied(&[]);
        other.place = self.place.clone();
        other.palette = palette.min(self.palettes().saturating_sub(1));
        other
    }
    fn palette_color(&self, budget: &Budget, entry: u16, alpha: f32, ink: Color) -> Color {
        let find = || {
            let d = self.table(b"CPAL", budget);
            if entry >= d.u16(2)? {
                return None;
            }
            let at = d.n16(Num::from(self.palette) * 2 + 12)? + entry;
            let [b, g, r, a] = d.link32(8)?.tag(at * 4)?;
            Some([r, g, b, a])
        };
        let mut c = if entry == INK { ink } else { find().unwrap_or([0; 4]) };
        c[3] = (f32::from(c[3]) * alpha.clamp(0.0, 1.0) + 0.5) as u8;
        c
    }

    /// Whether any glyph of the font may have colors of its own.
    pub fn is_colored(&self) -> bool {
        [b"COLR", b"sbix", b"CBDT"].iter().any(|t| self.has(t)) // three turns
    }
    /// A glyph's colors, where it has them: `ink` is the color of the text, and `pixels` how large an em is drawn.
    pub(crate) fn colored(&self, glyph: u16, pixels: f32, ink: Color) -> Option<Colored<'_>> {
        let budget = Budget::new(COLORED);
        self.layers(&budget, glyph, ink).or_else(|| self.standard_picture(&budget, glyph, pixels)).or_else(|| self.strike_picture(&budget, glyph, pixels))
    }

    fn layers(&self, budget: &Budget, glyph: u16, ink: Color) -> Option<Colored<'_>> {
        let d = self.table(b"COLR", budget);
        let mut work = Work { face: self, d, ink, acts: Vec::new(), fills: 0, whole: None };
        // A graph goes before layers.
        if d.u16(0)? >= 1 {
            if let Some(paint) = work.base(glyph) {
                let clip = work.clip(glyph);
                // What cannot be read is left out, and what was read before it stays.
                work.paint(paint, &SAME, DEPTH);
                let whole = match (clip, work.whole) {
                    (Some(c), _) => c,
                    (None, Some(w)) => w,
                    (None, None) => [0.0; 4],
                };
                return Some(Colored::Acts(work.acts, whole));
            }
        }
        let bases = d.link32(4)?;
        let i = search(d.n16(2)?, |i| Some(bases.u16(i * 6)?.cmp(&glyph)))?;
        let (first, count) = (bases.n16(i * 6 + 2)?, bases.n16(i * 6 + 4)?);
        let layers = d.link32(8)?;
        let all = d.n16(12)?;
        for k in budget.count(count.min(ACTS)).map(|k| first + k).take_while(|&k| k < all) {
            let (Some(path), Some(entry)) = (work.outline(layers.u16(k * 4)?, &SAME), layers.u16(k * 4 + 2)) else { continue };
            work.fill(Some(path), Paint::Color(self.palette_color(budget, entry, 1.0, ink)), SAME);
        }
        let whole = work.whole.unwrap_or([0.0; 4]);
        Some(Colored::Acts(work.acts, whole))
    }

    /// A picture of `sbix`: of the smallest size that is large enough, or else of the largest.
    fn standard_picture(&self, budget: &Budget, glyph: u16, pixels: f32) -> Option<Colored<'_>> {
        let d = self.table(b"sbix", budget);
        let count = d.n32(4)?.min(256);
        let mut best = None;
        for i in budget.count(count) {
            let Some(strike) = d.link32(8 + i * 4) else { continue };
            let Some(size) = strike.u16(0).map(f32::from).filter(|&s| s > 0.0) else { continue };
            let read = |g: u16| {
                let (from, to) = (strike.n32(Num::from(g) * 4 + 4)?, strike.n32(Num::from(g) * 4 + 8)?);
                strike.part(from, to.checked_sub(from)?).filter(|p| p.len() > 8)
            };
            let Some(mut picture) = read(glyph) else { continue };
            if picture.tag(4) == Some(*b"dupe") {
                let Some(p) = picture.u16(8).and_then(read) else { continue };
                picture = p;
            }
            if picture.tag(4) != Some(*b"png ") {
                continue;
            }
            if best.is_none_or(|(s, _)| better(size, s, pixels)) {
                best = Some((size, picture));
            }
        }
        let (size, picture) = best?;
        let scale = self.units() / size;
        // The place of a picture is from the corner of the glyph's box where it has an outline.
        let corner = self.bounds_by(glyph, budget).map_or([0.0; 2], |b| [b[0], b[1]]);
        let (x, y) = (f32::from(picture.i16(0)?), f32::from(picture.i16(2)?));
        Some(Colored::Picture { png: within(self.bytes(), picture.from(8)?.bytes())?, left: corner[0] + x * scale, bottom: corner[1] + y * scale, scale })
    }

    /// A picture of `CBDT`, which `CBLC` finds.
    fn strike_picture(&self, budget: &Budget, glyph: u16, pixels: f32) -> Option<Colored<'_>> {
        let (list, data) = (self.table(b"CBLC", budget), self.table(b"CBDT", budget));
        let mut best: Option<(f32, Colored<'_>)> = None;
        for i in budget.count(list.n32(4)?.min(256)) {
            let Some(size) = list.part(8 + i * 48, 48) else { break };
            let Some(ppem) = size.u8(45).filter(|&p| p > 0) else { continue };
            if best.as_ref().is_some_and(|b| !better(ppem.into(), b.0, pixels)) {
                continue;
            }
            let find = || {
                let tables = list.from(size.n32(0)?)?;
                let scale = self.units() / f32::from(ppem);
                let k = budget.count(size.n32(8)?).find(|&k| tables.u16(k * 8).zip(tables.u16(k * 8 + 2)).is_some_and(|(a, b)| (a..=b).contains(&glyph)))?;
                let (first, sub) = (tables.u16(k * 8)?, tables.from(tables.n32(k * 8 + 4)?)?);
                let n = Num::from(glyph) - first;
                let (format, image, base) = (sub.u16(0)?, sub.u16(2)?, sub.n32(4)?);
                // For the formats that give all glyphs one size `metrics` is where that of the table is.
                let (at, metrics) = match format {
                    1 => (sub.n32(8 + n * 4)?, None),
                    2 => (sub.n32(8)? * n, sub.from(12)),
                    3 => (sub.n16(8 + n * 2)?, None),
                    4 => {
                        let i = search(sub.n32(8)?, |i| Some(sub.u16(12 + i * 4)?.cmp(&glyph)))?;
                        (sub.n16(14 + i * 4)?, None)
                    }
                    5 => {
                        let i = search(sub.n32(20)?, |i| Some(sub.u16(24 + i * 2)?.cmp(&glyph)))?;
                        (sub.n32(8)? * i, sub.from(12))
                    }
                    _ => return None,
                };
                let d = data.from(base + at)?;
                let (metrics, skip) = match image { 17 => (d, 5), 18 => (d, 8), 19 => (metrics?, 0), _ => return None };
                let (height, x, y) = (f32::from(metrics.u8(0)?), f32::from(metrics.i8(2)?), f32::from(metrics.i8(3)?));
                let png = within(self.bytes(), d.part(skip + 4, d.n32(skip)?)?.bytes())?;
                Some(Colored::Picture { png, left: x * scale, bottom: (y - height) * scale, scale })
            };
            if let Some(found) = find() {
                best = Some((ppem.into(), found));
            }
        }
        best.map(|b| b.1)
    }
}
/// A picture of one size is better than one of another where `pixels` are wanted.
fn better(size: f32, than: f32, pixels: f32) -> bool {
    if than < pixels { size > than } else { size >= pixels && size < than }
}

struct Work<'a> {
    face: &'a Face,
    d: Data<'a>,
    ink: Color,
    acts: Vec<Act>,
    /// What was made so far, which one glyph has only so much of.
    fills: usize,
    whole: Option<[f32; 4]>,
}

/// Numbers of a paint table that a variation may change.
struct Numbers<'a> {
    d: Data<'a>,
    face: &'a Face,
    table: Data<'a>,
    /// The first number of their variations.
    base: Option<u32>,
}
impl Numbers<'_> {
    fn by(&self, k: u32) -> f32 {
        let find = || {
            let index = self.base?.checked_add(k)?;
            let (outer, inner) = vary::mapped(self.table.link32(26), index)?;
            vary::delta(self.table.link32(30)?, outer, inner, self.face.place())
        };
        if self.face.place().is_empty() { 0.0 } else { find().unwrap_or(0.0) }
    }
    fn units(&self, at: impl Into<Num>, k: u32) -> Option<f32> {
        Some(f32::from(self.d.i16(at)?) + self.by(k))
    }
    fn size(&self, at: impl Into<Num>, k: u32) -> Option<f32> {
        Some((f32::from(self.d.u16(at)?) + self.by(k)).max(0.0))
    }
    fn part(&self, at: impl Into<Num>, k: u32) -> Option<f32> {
        Some(self.d.f2dot14(at)? + self.by(k) / 16384.0)
    }
    fn fixed(&self, at: impl Into<Num>, k: u32) -> Option<f32> {
        Some(self.d.fixed(at)? + self.by(k) / 65536.0)
    }
}

impl<'a> Work<'a> {
    /// The paint of a glyph.
    fn base(&self, glyph: u16) -> Option<Data<'a>> {
        let list = self.d.link32(14)?;
        let i = search(list.n32(0)?, |i| Some(list.u16(4 + i * 6)?.cmp(&glyph)))?;
        list.link32(6 + i * 6)
    }
    fn clip(&self, glyph: u16) -> Option<[f32; 4]> {
        let list = self.d.link32(22)?;
        let i = search(list.n32(1)?, |i| {
            let (a, b) = (list.u16(5 + i * 7)?, list.u16(7 + i * 7)?);
            Some(if glyph < a { core::cmp::Ordering::Greater } else if glyph > b { core::cmp::Ordering::Less } else { core::cmp::Ordering::Equal })
        })?;
        let d = list.from(list.n24(9 + i * 7)?)?;
        let n = self.numbers(d, if d.u8(0)? == 2 { d.u32(9) } else { None });
        Some([n.units(1, 0)?, n.units(3, 1)?, n.units(5, 2)?, n.units(7, 3)?])
    }
    fn numbers(&self, d: Data<'a>, base: Option<u32>) -> Numbers<'a> {
        Numbers { d, face: self.face, table: self.d, base: base.filter(|&b| b != u32::MAX) }
    }
    fn outline(&self, glyph: u16, matrix: &Matrix) -> Option<Path> {
        let mut path = Path::new();
        self.face.draw(glyph, self.d.budget(), &mut path).ok()?;
        self.d.budget().spend(2 * path.steps.len())?;
        path.transform(matrix);
        Some(path)
    }
    fn act(&mut self, act: Act) -> Option<()> {
        // A path of many points counts for more.
        let size = match &act {
            Act::Fill { path: Some(p), .. } | Act::Keep(p) => 1 + p.steps.len() / 256,
            _ => 1,
        };
        self.fills += size;
        if self.fills > ACTS {
            return None;
        }
        self.acts.push(act);
        Some(())
    }
    fn fill(&mut self, path: Option<Path>, paint: Paint, matrix: Matrix) -> Option<()> {
        for step in path.iter().flat_map(|p| &p.steps) { // paid above
            let mut add = |p: [f32; 2]| {
                let b = self.whole.get_or_insert([p[0], p[1], p[0], p[1]]);
                *b = [b[0].min(p[0]), b[1].min(p[1]), b[2].max(p[0]), b[3].max(p[1])];
            };
            match *step {
                Step::Move(a) | Step::Line(a) => add(a),
                Step::Quad(a, b) => { add(a); add(b) }
                Step::Cubic(a, b, c) => { add(a); add(b); add(c) }
                Step::Close => {}
            }
        }
        self.act(Act::Fill { path, paint, matrix })
    }

    /// The stops of a gradient, in order.
    fn line(&self, d: Data<'a>, varied: bool) -> Option<(Vec<Stop>, Extend)> {
        let extend = match d.u8(0)? { 1 => Extend::Repeat, 2 => Extend::Reflect, _ => Extend::Pad };
        let size = if varied { 10 } else { 6 };
        let mut stops = Vec::new();
        for i in d.budget().count(d.n16(1)?.min(STOPS)) {
            let s = d.part(3 + i * size, size)?;
            let n = self.numbers(s, if varied { s.u32(6) } else { None });
            stops.push(Stop { at: n.part(0, 0)?, color: self.face.palette_color(d.budget(), s.u16(2)?, n.part(4, 1)?, self.ink) });
        }
        stops.sort_by(|a, b| a.at.total_cmp(&b.at));
        (!stops.is_empty()).then_some((stops, extend))
    }

    /// The paint of a table that only fills.
    fn plain(&self, d: Data<'a>) -> Option<Option<Paint>> {
        let format = d.u8(0)?;
        let varied = format % 2 == 1;
        let after = match format { 2 | 3 => 5, 4..=7 => 16, 8 | 9 => 12, _ => return None };
        let n = self.numbers(d, if varied { d.u32(after) } else { None });
        if format < 4 {
            return Some(Some(Paint::Color(self.face.palette_color(d.budget(), d.u16(1)?, n.part(3, 0)?, self.ink))));
        }
        let (stops, extend) = self.line(d.from(d.n24(1)?)?, varied)?;
        Some(Some(match format {
            4 | 5 => {
                let p: Vec<f32> = (0..6).map(|i| n.units(4 + i * 2, i as u32)).collect::<Option<_>>()?; // six turns
                let (along, across) = ([p[2] - p[0], p[3] - p[1]], [p[4] - p[0], p[5] - p[1]]);
                // The colors do not change along the line from the first point to the third.
                let length = across[0] * across[0] + across[1] * across[1];
                if length == 0.0 || along == [0.0; 2] || along[0] * across[1] == along[1] * across[0] {
                    return Some(None);
                }
                let back = (along[0] * across[0] + along[1] * across[1]) / length;
                Paint::Linear { from: [p[0], p[1]], to: [p[2] - back * across[0], p[3] - back * across[1]], stops, extend }
            }
            6 | 7 => {
                let (from, to) = (([n.units(4, 0)?, n.units(6, 1)?], n.size(8, 2)?), ([n.units(10, 3)?, n.units(12, 4)?], n.size(14, 5)?));
                if from == to || from.1 == 0.0 && to.1 == 0.0 {
                    return Some(None);
                }
                Paint::Radial { from, to, stops, extend }
            }
            _ => {
                let (from, to) = ((n.part(8, 2)? + 1.0) / 2.0, (n.part(10, 3)? + 1.0) / 2.0);
                let mut stops = stops;
                for s in &mut stops { // STOPS at most
                    s.at = from + s.at * (to - from);
                }
                if to < from { stops.reverse(); }
                Paint::Sweep { center: [n.units(4, 0)?, n.units(6, 1)?], stops, extend }
            }
        }))
    }

    /// The matrix of a table that has one, and the paint that it is for.
    fn moved(&self, d: Data<'a>) -> Option<(Matrix, Data<'a>)> {
        let format = d.u8(0)?;
        let under = d.from(d.n24(1)?)?;
        if let 12 | 13 = format {
            let m = d.from(d.n24(4)?)?;
            let n = self.numbers(m, if format == 13 { m.u32(24) } else { None });
            let v: Vec<f32> = (0..6).map(|i| n.fixed(i * 4, i as u32)).collect::<Option<_>>()?; // six turns
            return Some(([v[0], v[2], v[4], v[1], v[3], v[5]], under));
        }
        // The numbers before the center, and whether there is one.
        let (count, center) = match format { 14..=17 | 28 | 29 => (2, false), 18 | 19 | 30 | 31 => (2, true), 20 | 21 | 24 | 25 => (1, false), 22 | 23 | 26 | 27 => (1, true), _ => return None };
        let end = 4 + 2 * (count + if center { 2 } else { 0 });
        let n = self.numbers(d, if format % 2 == 1 { d.u32(end) } else { None });
        if format < 16 {
            return Some(([1.0, 0.0, n.units(4, 0)?, 0.0, 1.0, n.units(6, 1)?], under));
        }
        let a = n.part(4, 0)?;
        let b = if count == 2 { n.part(6, 1)? } else { a };
        let tangent = |v: f32| { let (s, c) = turn(v / 2.0); if c == 0.0 { 0.0 } else { s / c } };
        let m = match format {
            16..=23 => [a, 0.0, 0.0, 0.0, b, 0.0],
            24..=27 => { let (s, c) = turn(a / 2.0); [c, -s, 0.0, s, c, 0.0] }
            _ => [1.0, -tangent(a), 0.0, tangent(b), 1.0, 0.0],
        };
        if !center {
            return Some((m, under));
        }
        let (x, y) = (n.units(4 + 2 * count, count as u32)?, n.units(6 + 2 * count, count as u32 + 1)?);
        Some((times(&times(&[1.0, 0.0, x, 0.0, 1.0, y], &m), &[1.0, 0.0, -x, 0.0, 1.0, -y]), under))
    }

    /// Draw a paint table. `None` ends the glyph: its graph is too large, too deep, or goes round.
    fn paint(&mut self, d: Data<'a>, matrix: &Matrix, depth: u32) -> Option<()> {
        let depth = depth.checked_sub(1)?;
        self.fills += 1;
        if self.fills > ACTS {
            return None;
        }
        match d.u8(0)? {
            1 => {
                let layers = self.d.link32(18)?;
                let first = d.u32(2)?;
                for i in d.budget().count(d.u8(1)?) {
                    let k = Some(i + first).filter(|&k| layers.n32(0).is_some_and(|n| k < n))?;
                    self.paint(layers.link32(4 + k * 4)?, matrix, depth)?;
                }
            }
            2..=9 => if let Some(paint) = self.plain(d)? {
                self.fill(None, paint, *matrix)?;
            }
            10 => {
                let path = self.outline(d.u16(4)?, matrix)?;
                let (mut under, mut inner) = (d.from(d.n24(1)?)?, *matrix);
                // Most of them have only a fill below, perhaps one that is moved.
                let mut left = depth;
                while let Some((m, next)) = self.moved(under) { // DEPTH at most
                    left = left.checked_sub(1)?;
                    (inner, under) = (times(&inner, &m), next);
                }
                if (2..=9).contains(&under.u8(0)?) {
                    if let Some(paint) = self.plain(under)? {
                        self.fill(Some(path), paint, inner)?;
                    }
                } else {
                    self.act(Act::Begin)?;
                    self.paint(under, &inner, left)?;
                    self.act(Act::Keep(path))?;
                    self.act(Act::End(mode::OVER))?;
                }
            }
            11 => {
                let under = self.base(d.u16(1)?)?;
                self.paint(under, matrix, depth)?;
            }
            12..=31 => {
                let (m, under) = self.moved(d)?;
                self.paint(under, &times(matrix, &m), depth)?;
            }
            32 => {
                let (source, back) = (d.from(d.n24(1)?)?, d.from(d.n24(5)?)?);
                let blend = match d.u8(4)? {
                    0 => return Some(()),
                    1 => return self.paint(source, matrix, depth),
                    2 => return self.paint(back, matrix, depth),
                    4 => return self.both(source, back, matrix, depth, mode::OVER),
                    5 => return self.both(source, back, matrix, depth, mode::KEEP),
                    6 => return self.both(back, source, matrix, depth, mode::KEEP),
                    7 => return self.both(source, back, matrix, depth, mode::CUT),
                    8 => return self.both(back, source, matrix, depth, mode::CUT),
                    9 => return self.atop(source, back, matrix, depth),
                    10 => return self.atop(back, source, matrix, depth),
                    11 => {
                        // Each without the other.
                        self.act(Act::Begin)?;
                        self.both(back, source, matrix, depth, mode::CUT)?;
                        self.act(Act::Begin)?;
                        self.both(source, back, matrix, depth, mode::CUT)?;
                        self.act(Act::End(mode::PLUS))?;
                        return self.act(Act::End(mode::OVER));
                    }
                    12 => mode::PLUS,
                    m @ 13..=22 => u32::from(m) - 11,
                    23 => 1,
                    m @ 24..=27 => u32::from(m) - 12,
                    _ => mode::OVER,
                };
                self.both(back, source, matrix, depth, blend)?;
            }
            _ => {}
        }
        Some(())
    }
    /// Two paints by themselves: `first`, and then `second` on it in a mode.
    fn both(&mut self, first: Data<'a>, second: Data<'a>, matrix: &Matrix, depth: u32, blend: u32) -> Option<()> {
        self.act(Act::Begin)?;
        self.paint(first, matrix, depth)?;
        self.act(Act::Begin)?;
        self.paint(second, matrix, depth)?;
        self.act(Act::End(blend))?;
        self.act(Act::End(mode::OVER))
    }
    /// `top` on `back`, and only where that is.
    fn atop(&mut self, top: Data<'a>, back: Data<'a>, matrix: &Matrix, depth: u32) -> Option<()> {
        self.act(Act::Begin)?;
        self.paint(back, matrix, depth)?;
        self.both(top, back, matrix, depth, mode::KEEP)?;
        self.act(Act::End(mode::OVER))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn angles_are_turns() {
        for (t, s, c) in [(0.0, 0.0, 1.0), (0.25, 1.0, 0.0), (0.5, 0.0, -1.0), (-0.25, -1.0, 0.0), (0.125, 0.707_106_77, 0.707_106_77), (1.375, 0.707_106_77, -0.707_106_77), (-0.4, -0.587_785_25, -0.809_017)] {
            let (a, b) = turn(t);
            assert!((a - s).abs() < 1e-6 && (b - c).abs() < 1e-6, "{t}: {a} {b}");
        }
    }
}
