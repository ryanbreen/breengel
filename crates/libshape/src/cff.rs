//! PostScript's outlines: the Compact Font Format (Adobe's Technical Notes 5176 and 5177) and its second version in OpenType.

use alloc::vec::Vec;

use libfont::path::Path;

use crate::data::{search, Data, Num};
use crate::vary;

/// The deepest that subroutines may call each other, and the numbers that may wait.
const DEPTH: u32 = 10;
const STACK: usize = 513;

/// What glyphs of one kind share: a list of subroutines, and the variations that hold at first.
#[derive(Clone, Default)]
struct Private {
    subroutines: Option<Index>,
    variation: u16,
}

pub(crate) struct Cff {
    /// The second version.
    pub second: bool,
    strings: Index,
    globals: Option<Index>,
    privates: Vec<(Private, Option<[f32; 6]>)>,
    /// Where the kind of each glyph is written, when there are several.
    kinds: Option<Num>,
    charset: Num,
    store: Option<Num>,
}

/// A list of pieces of data, as places in the table.
#[derive(Clone, Copy)]
struct Index {
    count: Num,
    size: Num,
    offsets: Num,
    /// One before the first byte of the first piece.
    base: Num,
}
impl Index {
    fn read(d: Data, at: impl Into<Num>, second: bool) -> Option<(Self, Num)> {
        let at = at.into();
        let (count, at) = if second { (d.n32(at)?, at + 4) } else { (d.n16(at)?, at + 2) };
        if count == 0 {
            return Some((Self { count, size: 1.into(), offsets: 0.into(), base: 0.into() }, at));
        }
        let size = d.n8(at)?;
        if size < 1 || size > 4 || count > d.len() {
            return None;
        }
        let offsets = at + 1;
        let index = Self { count, size, offsets, base: offsets + (count + 1) * size - 1 };
        let end = index.base + index.offset(d, count)?;
        Some((index, end))
    }
    fn offset(&self, d: Data, i: Num) -> Option<Num> {
        let at = self.offsets + i * self.size;
        let mut v = Num::default();
        for k in d.budget().count(self.size) { v = v * 256 + d.n8(at + k)?; }
        Some(v)
    }
    fn get<'a>(&self, d: Data<'a>, i: Num) -> Option<Data<'a>> {
        if i >= self.count {
            return None;
        }
        let (from, to) = (self.offset(d, i)?, self.offset(d, i + 1)?);
        d.part(self.base + from, to.checked_sub(from)?)
    }
    /// Subroutines are called by numbers that are less by this.
    fn bias(&self) -> i32 {
        if self.count < 1240 { 107 } else if self.count < 33900 { 1131 } else { 32768 }
    }
}

/// The values of a dictionary that are used here, by their operators.
fn dictionary(d: Data, mut found: impl FnMut(u16, &[f64])) -> Option<()> {
    let (mut at, mut values) = (Num::default(), Vec::new());
    while at < d.len() { // reads
        let b = d.u8(at)?;
        at = at + 1;
        match b {
            0..=24 => {
                let op = if b == 12 { at = at + 1; 0x0c00 | u16::from(d.u8(at - 1)?) } else { b.into() };
                // A blend of a second version leaves the values of the font as it is without variations.
                if op == 23 {
                    let n = Num::from(*values.last()?).at();
                    values.truncate(n);
                } else {
                    found(op, &values);
                    values.clear();
                }
            }
            28 => { values.push(d.i16(at)?.into()); at = at + 2; }
            29 => { values.push(d.i32(at)?.into()); at = at + 4; }
            30 => {
                let (mut whole, mut point, mut power, mut minus, mut exponent) = (0f64, 0i32, 0i32, 1f64, 0i32);
                'number: loop { // reads
                    let b = d.u8(at)?;
                    at = at + 1;
                    for n in [b >> 4, b & 15] { // two turns
                        match n {
                            0..=9 if exponent != 0 => power = (power * 10 + i32::from(n)).min(400),
                            0..=9 => { whole = whole * 10.0 + f64::from(n); if point > 0 && point < 400 { point += 1; } }
                            10 => point = 1,
                            11 => exponent = 1,
                            12 => exponent = -1,
                            14 => minus = -1.0,
                            15 => break 'number,
                            _ => {}
                        }
                    }
                }
                let by = power * exponent - (point - 1).max(0);
                let mut v = whole * minus;
                for _ in d.budget().count(by.unsigned_abs().min(400)) { v = if by < 0 { v / 10.0 } else { v * 10.0 }; }
                values.push(v);
            }
            32..=246 => values.push(f64::from(b) - 139.0),
            247..=250 => { values.push((f64::from(b) - 247.0) * 256.0 + f64::from(d.u8(at)?) + 108.0); at = at + 1; }
            251..=254 => { values.push(-(f64::from(b) - 251.0) * 256.0 - f64::from(d.u8(at)?) - 108.0); at = at + 1; }
            _ => return None,
        }
        if values.len() > STACK {
            return None;
        }
    }
    Some(())
}

fn matrix(v: &[f64]) -> Option<[f32; 6]> {
    let v: [f64; 6] = v.try_into().ok()?;
    Some(v.map(|v| v as f32))
}

impl Cff {
    pub fn parse(d: Data, second: bool) -> Option<Self> {
        let head = d.n8(2)?;
        let (top, globals) = if second {
            let size = d.n16(3)?;
            (d.part(head, size)?, Index::read(d, head + size, true)?.0)
        } else {
            let (_, tops) = Index::read(d, head, false)?;
            let (tops, strings) = Index::read(d, tops, false)?;
            let (_, globals) = Index::read(d, strings, false)?;
            (tops.get(d, 0.into())?, Index::read(d, globals, false)?.0)
        };
        let (mut strings, mut charset, mut private, mut list, mut kinds, mut store, mut whole, mut kind) = (Num::default(), Num::default(), None, None, None, None, None, 2.0);
        dictionary(top, |op, v| match (op, v) {
            (17, [at]) => strings = Num::from(*at),
            (15, [at]) => charset = Num::from(*at),
            (18, [size, at]) => private = Some((Num::from(*size), Num::from(*at))),
            (24, [at]) => store = Some(Num::from(*at) + 2),
            (0x0c07, v) => whole = matrix(v),
            (0x0c06, [k]) => kind = *k,
            (0x0c24, [at]) => list = Some(Num::from(*at)),
            (0x0c25, [at]) => kinds = Some(Num::from(*at)),
            _ => {}
        })?;
        if kind != 2.0 {
            return None;
        }
        let read = |place: Option<(Num, Num)>| {
            let mut p = Private::default();
            if let Some((size, at)) = place {
                let mut local = None;
                let part = d.part(at, size);
                if let Some(part) = part {
                    dictionary(part, |op, v| match (op, v) {
                        (19, [by]) => local = Some(Num::from(*by)),
                        (22, [v]) => p.variation = *v as u16,
                        _ => {}
                    });
                }
                p.subroutines = local.and_then(|by| Index::read(d, at + by, second)).map(|i| i.0);
            }
            p
        };
        let mut privates = Vec::new();
        if let Some(at) = list {
            let (fonts, _) = Index::read(d, at, second)?;
            for i in d.budget().count(fonts.count.min(256)) {
                let (mut place, mut own) = (None, None);
                let font = fonts.get(d, i)?;
                dictionary(font, |op, v| match (op, v) {
                    (18, [size, at]) => place = Some((Num::from(*size), Num::from(*at))),
                    (0x0c07, v) => own = matrix(v),
                    _ => {}
                })?;
                let both = match (whole, own) {
                    (Some(a), Some(b)) => Some([
                        b[0] * a[0] + b[1] * a[2], b[0] * a[1] + b[1] * a[3], b[2] * a[0] + b[3] * a[2], b[2] * a[1] + b[3] * a[3],
                        b[4] * a[0] + b[5] * a[2] + a[4], b[4] * a[1] + b[5] * a[3] + a[5],
                    ]),
                    (a, b) => a.or(b),
                };
                privates.push((read(place), both));
            }
        } else {
            privates.push((read(private), whole));
        }
        let (strings, _) = Index::read(d, strings, second)?;
        Some(Self { second, strings, globals: Some(globals), kinds: kinds.filter(|_| list.is_some()), privates, charset, store })
    }

    fn kind(&self, d: Data, glyph: u16) -> Option<Num> {
        let Some(at) = self.kinds else { return Some(Num::default()) };
        let d = d.from(at)?;
        let (count, size, wide) = match d.u8(0)? {
            0 => return d.n8(Num::from(glyph) + 1),
            3 => (d.n16(1)?, 3, false),
            4 => (d.n32(1)?, 6, true),
            _ => return None,
        };
        let head = if wide { 5 } else { 3 };
        let first = |i: Num| if wide { d.u32(i * size + head) } else { d.u16(i * size + head).map(u32::from) };
        let i = search(count, |i| Some(if first(i)? > glyph.into() { core::cmp::Ordering::Greater } else if first(i + 1)? <= glyph.into() { core::cmp::Ordering::Less } else { core::cmp::Ordering::Equal }))?;
        if wide { d.n16(i * size + head + 4) } else { d.n8(i * size + head + 2) }
    }

    pub fn outline(&self, d: Data, glyph: u16, place: &[f32], path: &mut Path) -> Option<()> {
        let (private, matrix) = self.privates.get(self.kind(d, glyph)?.at())?;
        let code = self.strings.get(d, glyph.into())?;
        let mut run = Run { font: self, d, private, place, path, stack: Vec::with_capacity(48), at: [0.0; 2], open: false, hints: Num::default(), wide: self.second, shares: None, variation: private.variation, kept: [0.0; 32] };
        let first = run.path.steps.len();
        if run.code(code, 0).is_none() {
            path.steps.truncate(first);
            return None;
        }
        if run.open {
            path.close();
        }
        // The matrix is to an em of 1, and the outline's units are those of `head`, which has nearly always the same.
        if let Some(m) = matrix.filter(|m| !(m[1] == 0.0 && m[2] == 0.0 && m[4] == 0.0 && m[5] == 0.0 && m[0] == m[3])) {
            let by = if m[3] != 0.0 { 1.0 / m[3] } else { 1000.0 };
            let mut part = Path { steps: path.steps.split_off(first) };
            part.transform(&[m[0] * by, m[2] * by, m[4] * by, m[1] * by, m[3] * by, m[5] * by]);
            path.steps.append(&mut part.steps);
        }
        Some(())
    }

    /// The glyph of a name of the standard encoding, for accents that `endchar` puts on a letter.
    fn standard(&self, d: Data, code: u8) -> Option<u16> {
        let name = match code {
            32..=126 => code - 31,
            161..=175 => code - 65,
            177..=180 => code - 66,
            182..=189 => code - 67,
            191 => 123,
            193..=200 => code - 69,
            202 | 203 => code - 70,
            205..=208 => code - 71,
            225 => 138,
            227 => 139,
            232..=235 => code - 92,
            241 => 144,
            245 => 145,
            248..=251 => code - 102,
            _ => return None,
        };
        let name = u16::from(name);
        // The first of the charsets that have no table is the names in their order.
        if self.charset == 0 {
            return Some(name);
        }
        if self.charset < 3 {
            return None;
        }
        let d = d.from(self.charset)?;
        let (format, mut glyph, mut at) = (d.u8(0)?, Num::from(1), Num::from(1));
        while glyph < self.strings.count { // reads
            let first = d.u16(at)?;
            let left = match format { 0 => Num::default(), 1 => d.n8(at + 2)?, _ => d.n16(at + 2)? };
            if let Some(n) = name.checked_sub(first).filter(|&n| left >= n) {
                return (glyph + n).u16();
            }
            glyph = glyph + left + 1;
            at = at + match format { 0 => 2, 1 => 3, _ => 4 };
        }
        None
    }
}

/// A glyph's program while it runs.
struct Run<'a, 'p> {
    font: &'a Cff,
    d: Data<'a>,
    private: &'a Private,
    place: &'a [f32],
    path: &'p mut Path,
    stack: Vec<f32>,
    at: [f32; 2],
    open: bool,
    hints: Num,
    /// The width, which comes before the first operator's values, was seen.
    wide: bool,
    /// How much of each region of a variation holds.
    shares: Option<Vec<f32>>,
    variation: u16,
    kept: [f32; 32],
}

impl Run<'_, '_> {
    fn step(&mut self, x: f32, y: f32) -> [f32; 2] {
        self.at = [self.at[0] + x, self.at[1] + y];
        self.at
    }
    fn go(&mut self, x: f32, y: f32) {
        if self.open {
            self.path.close();
        }
        self.open = true;
        let p = self.step(x, y);
        self.path.move_to(p[0], p[1]);
    }
    fn line(&mut self, x: f32, y: f32) {
        let p = self.step(x, y);
        if self.open { self.path.line_to(p[0], p[1]); }
    }
    fn curve(&mut self, v: [f32; 6]) {
        let (a, b, c) = (self.step(v[0], v[1]), self.step(v[2], v[3]), self.step(v[4], v[5]));
        if self.open { self.path.cubic_to(a, b, c); }
    }
    /// Take the width off the values of the first operator, which has `count` of its own, or an even number.
    fn width(&mut self, count: Option<usize>) {
        if !core::mem::replace(&mut self.wide, true) {
            let n = self.stack.len();
            if count.map_or(n % 2 == 1, |c| n > c) {
                self.stack.remove(0);
            }
        }
    }
    fn hint(&mut self) {
        self.width(None);
        self.hints = self.hints + self.stack.len() / 2;
        self.stack.clear();
    }
    fn regions(&mut self) -> Option<usize> {
        if self.shares.is_none() {
            let store = self.d.from(self.font.store?)?;
            let data = store.link32(Num::from(self.variation) * 4 + 8).filter(|_| self.variation < store.u16(6).unwrap_or(0))?;
            let (count, regions) = (data.n16(4)?, store.link32(2)?);
            let axes = regions.n16(0)?;
            let mut all = Vec::new();
            for i in self.d.budget().count(count) {
                all.push(if self.place.is_empty() { 0.0 } else { vary::region(regions, axes, data.u16(6 + i * 2)?, self.place)? });
            }
            self.shares = Some(all);
        }
        self.shares.as_ref().map(Vec::len)
    }

    /// Run a piece of code. It says whether the glyph has ended.
    fn code(&mut self, code: Data, depth: u32) -> Option<bool> {
        if depth > DEPTH {
            return None;
        }
        let (budget, d) = (self.d.budget(), code);
        let mut at = Num::default();
        // Each number is put down, and taken up again once by what uses it.
        while at < d.len() { // reads
            let b = d.u8(at)?;
            at = at + 1;
            let mut number = None;
            match b {
                28 => { number = Some(d.i16(at)?.into()); at = at + 2; }
                32..=246 => number = Some(f32::from(b) - 139.0),
                247..=250 => { number = Some((f32::from(b) - 247.0) * 256.0 + f32::from(d.u8(at)?) + 108.0); at = at + 1; }
                251..=254 => { number = Some(-(f32::from(b) - 251.0) * 256.0 - f32::from(d.u8(at)?) - 108.0); at = at + 1; }
                255 => { number = Some(d.fixed(at)?); at = at + 4; }
                _ => {}
            }
            if let Some(v) = number {
                if self.stack.len() >= STACK {
                    return None;
                }
                self.stack.push(v);
                continue;
            }
            match b {
                1 | 3 | 18 | 23 => self.hint(),
                19 | 20 => {
                    self.hint();
                    at = at + (self.hints + 7).over(8);
                }
                21 => {
                    self.width(Some(2));
                    let &[.., x, y] = &self.stack[..] else { return None };
                    self.go(x, y);
                    self.stack.clear();
                }
                22 | 4 => {
                    self.width(Some(1));
                    let v = *self.stack.last()?;
                    if b == 22 { self.go(v, 0.0) } else { self.go(0.0, v) }
                    self.stack.clear();
                }
                5 => {
                    let v = core::mem::take(&mut self.stack);
                    for p in v.chunks_exact(2) { // what was read
                        self.line(p[0], p[1]);
                    }
                }
                6 | 7 => {
                    let v = core::mem::take(&mut self.stack);
                    for (i, &v) in v.iter().enumerate() { // what was read
                        if (i % 2 == 0) == (b == 6) { self.line(v, 0.0) } else { self.line(0.0, v) }
                    }
                }
                8 | 24 | 25 => {
                    let v = core::mem::take(&mut self.stack);
                    let lines = if b == 25 { v.len().checked_sub(6)? / 2 * 2 } else { 0 };
                    for p in v[..lines].chunks_exact(2) { // what was read
                        self.line(p[0], p[1]);
                    }
                    let curves = v[lines..].chunks_exact(6);
                    let rest = curves.remainder();
                    for c in curves { // what was read
                        self.curve([c[0], c[1], c[2], c[3], c[4], c[5]]);
                    }
                    if b == 24 { self.line(*rest.first()?, *rest.get(1)?); }
                }
                26 | 27 => {
                    let v = core::mem::take(&mut self.stack);
                    let odd = v.len() % 4 == 1;
                    let mut first = if odd { v[0] } else { 0.0 };
                    for c in v[usize::from(odd)..].chunks_exact(4) { // what was read
                        self.curve(if b == 26 { [first, c[0], c[1], c[2], 0.0, c[3]] } else { [c[0], first, c[1], c[2], c[3], 0.0] });
                        first = 0.0;
                    }
                }
                30 | 31 => {
                    let v = core::mem::take(&mut self.stack);
                    let mut across = b == 31;
                    let count = v.len() / 4;
                    for (i, c) in v.chunks_exact(4).enumerate() { // what was read
                        let last = if i + 1 == count && v.len() % 4 == 1 { v[v.len() - 1] } else { 0.0 };
                        self.curve(if across { [c[0], 0.0, c[1], c[2], last, c[3]] } else { [0.0, c[0], c[1], c[2], c[3], last] });
                        across = !across;
                    }
                }
                10 | 29 => {
                    let list = if b == 10 { self.private.subroutines } else { self.font.globals }?;
                    let i = (self.stack.pop()? as i32).checked_add(list.bias()).filter(|&i| i >= 0)?;
                    let code = list.get(self.d, i.into())?;
                    if self.code(code, depth + 1)? {
                        return Some(true);
                    }
                }
                11 => return Some(false),
                14 => {
                    self.width(Some(if self.stack.len() > 3 { 4 } else { 0 }));
                    if let &[x, y, base, accent] = &self.stack[..] {
                        if depth > DEPTH / 2 {
                            return None;
                        }
                        // A letter with an accent, both by their codes.
                        self.stack.clear();
                        if core::mem::take(&mut self.open) { self.path.close(); }
                        for (code, from) in [(base, [0.0; 2]), (accent, [x, y])] { // two turns
                            let glyph = self.font.standard(self.d, code as u8)?;
                            let code = self.font.strings.get(self.d, glyph.into())?;
                            (self.at, self.hints, self.wide) = (from, Num::default(), false);
                            self.code(code, DEPTH / 2 + 1)?;
                            if core::mem::take(&mut self.open) { self.path.close(); }
                            self.stack.clear();
                        }
                    }
                    return Some(true);
                }
                15 => {
                    let other = self.stack.pop()? as u16;
                    if core::mem::replace(&mut self.variation, other) != other { self.shares = None; }
                }
                16 => {
                    let (n, count) = (Num::from(f64::from(self.stack.pop()?)).at(), self.regions()?);
                    let first = self.stack.len().checked_sub(n.checked_mul(count + 1)?)?;
                    budget.spend(n * count)?;
                    for i in 0..n { // paid above
                        let by: f32 = self.shares.as_ref()?.iter().enumerate().map(|(k, s)| s * self.stack[first + n + i * count + k]).sum(); // paid above
                        self.stack[first + i] += by;
                    }
                    self.stack.truncate(first + n);
                }
                12 => {
                    let op = d.u8(at)?;
                    at = at + 1;
                    self.escape(op)?;
                }
                _ => return None,
            }
        }
        Some(false)
    }

    fn escape(&mut self, op: u8) -> Option<()> {
        match op {
            34 => {
                let [a, b, c, e, f, g, h] = self.stack[..].try_into().ok()?;
                self.curve([a, 0.0, b, c, e, 0.0]);
                self.curve([f, 0.0, g, -c, h, 0.0]);
                self.stack.clear();
            }
            35 => {
                let v: [f32; 13] = self.stack[..].try_into().ok()?;
                self.curve([v[0], v[1], v[2], v[3], v[4], v[5]]);
                self.curve([v[6], v[7], v[8], v[9], v[10], v[11]]);
                self.stack.clear();
            }
            36 => {
                let v: [f32; 9] = self.stack[..].try_into().ok()?;
                self.curve([v[0], v[1], v[2], v[3], v[4], 0.0]);
                self.curve([v[5], 0.0, v[6], v[7], v[8], -(v[1] + v[3] + v[7])]);
                self.stack.clear();
            }
            37 => {
                let v: [f32; 11] = self.stack[..].try_into().ok()?;
                let (x, y) = (v[0] + v[2] + v[4] + v[6] + v[8], v[1] + v[3] + v[5] + v[7] + v[9]);
                self.curve([v[0], v[1], v[2], v[3], v[4], v[5]]);
                self.curve(if x.abs() > y.abs() { [v[6], v[7], v[8], v[9], v[10], -y] } else { [v[6], v[7], v[8], v[9], -x, v[10]] });
                self.stack.clear();
            }
            _ => self.arithmetic(op)?,
        }
        Some(())
    }

    fn arithmetic(&mut self, op: u8) -> Option<()> {
        let yes = |v: bool| if v { 1.0 } else { 0.0 };
        let made = match op {
            3 => { let (b, a) = (self.stack.pop()?, self.stack.pop()?); yes(a != 0.0 && b != 0.0) }
            4 => { let (b, a) = (self.stack.pop()?, self.stack.pop()?); yes(a != 0.0 || b != 0.0) }
            5 => yes(self.stack.pop()? == 0.0),
            9 => self.stack.pop()?.abs(),
            10 => { let (b, a) = (self.stack.pop()?, self.stack.pop()?); a + b }
            11 => { let (b, a) = (self.stack.pop()?, self.stack.pop()?); a - b }
            12 => { let (b, a) = (self.stack.pop()?, self.stack.pop()?); if b == 0.0 { return None } else { a / b } }
            14 => -self.stack.pop()?,
            15 => { let (b, a) = (self.stack.pop()?, self.stack.pop()?); yes(a == b) }
            18 => return self.stack.pop().map(|_| ()),
            20 => {
                let (i, v) = (self.stack.pop()?, self.stack.pop()?);
                *self.kept.get_mut(Num::from(f64::from(i)).at())? = v;
                return Some(());
            }
            21 => { let i = self.stack.pop()?; *self.kept.get(Num::from(f64::from(i)).at())? }
            22 => {
                let (v2, v1, s2, s1) = (self.stack.pop()?, self.stack.pop()?, self.stack.pop()?, self.stack.pop()?);
                if v1 <= v2 { s1 } else { s2 }
            }
            23 => 0.5,
            24 => { let (b, a) = (self.stack.pop()?, self.stack.pop()?); a * b }
            26 => crate::glyf::sqrt(self.stack.pop()?),
            27 => { let a = *self.stack.last()?; a }
            28 => {
                let (b, a) = (self.stack.pop()?, self.stack.pop()?);
                self.stack.push(b);
                a
            }
            29 => {
                let i = Num::from(f64::from(self.stack.pop()?));
                *self.stack.get(Num::from(self.stack.len()).checked_sub(i + 1)?.at())?
            }
            30 => {
                let (j, n) = (self.stack.pop()? as i64, Num::from(f64::from(self.stack.pop()?)).at());
                let first = self.stack.len().checked_sub(n)?;
                self.d.budget().spend(n)?;
                if n > 0 { self.stack[first..].rotate_right(j.rem_euclid(n as i64) as usize); }
                return Some(());
            }
            // Of an old kind, without effect.
            0 => return Some(()),
            _ => return None,
        };
        if self.stack.len() >= STACK {
            return None;
        }
        self.stack.push(made);
        Some(())
    }
}
