//! A font as it is shaped and drawn: one face of a file, at one place on its axes.

use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec::Vec;

use libfont::path::{next_id, Outlines, Path};
pub use libfont::FontError;

use crate::cff::Cff;
use crate::data::{search, Data};
use crate::layout::Table;
use crate::vary::{self, Axis};
use crate::{glyf, Tag};

/// The tables that are read, by their places in `Face::tables`.
pub(crate) const TABLES: [Tag; 32] = [
    *b"head", *b"hhea", *b"maxp", *b"cmap", *b"hmtx", *b"OS/2", *b"glyf", *b"loca", *b"CFF ", *b"CFF2", *b"GSUB", *b"GPOS", *b"GDEF", *b"kern", *b"fvar", *b"avar", *b"gvar", *b"HVAR", *b"MVAR",
    *b"COLR", *b"CPAL", *b"sbix", *b"CBLC", *b"CBDT", *b"morx", *b"kerx", *b"ankr", *b"post", *b"vhea", *b"vmtx", *b"feat", *b"trak",
];

/// The lines of a font, in its units.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Metrics {
    /// Above the baseline.
    pub ascent: f32,
    /// Below it, where less than 0 is under the baseline.
    pub descent: f32,
    pub gap: f32,
    pub x_height: f32,
    pub cap_height: f32,
    /// The middle of the line under text, and how thick it is.
    pub underline: f32,
    pub underline_size: f32,
    /// The top of the line through text, and how thick it is.
    pub strikeout: f32,
    pub strikeout_size: f32,
}

/// Where the glyphs of characters are written.
#[derive(Clone, Copy, Default)]
struct Map {
    at: u32,
    format: u8,
    /// The letters of a font of symbols are at U+F000 and on.
    symbols: bool,
    /// The map of letters with variation selectors, or 0.
    selectors: u32,
}

/// The bytes of a file: its own, or what the caller holds.
enum Bytes {
    Own(Arc<[u8]>),
    Lent(Arc<dyn AsRef<[u8]> + Send + Sync>),
}
impl core::ops::Deref for Bytes {
    type Target = [u8];
    fn deref(&self) -> &[u8] {
        match self {
            Self::Own(d) => d,
            Self::Lent(d) => (**d).as_ref(),
        }
    }
}

pub(crate) struct File {
    data: Bytes,
    tables: [(u32, u32); TABLES.len()],
    units: u16,
    glyphs: u16,
    advances: u16,
    /// Where the directory of this face is.
    first: u32,
    map: Map,
    axes: Vec<Axis>,
    cff: Option<Cff>,
    pub gsub: Table,
    pub gpos: Table,
}

/// One face of a font file. A copy is cheap.
#[derive(Clone)]
pub struct Face {
    pub(crate) file: Arc<File>,
    pub(crate) place: Arc<[f32]>,
    pub(crate) palette: u16,
    id: u64,
}

impl Face {
    /// How many faces a file has: more than one in a collection.
    pub fn count(data: &[u8]) -> u32 {
        let d = Data(data);
        if d.tag(0) == Some(*b"ttcf") { d.u32(8).unwrap_or(0).min(data.len() as u32 / 4) } else { 1 }
    }

    /// Read face `index` of a file. What is wrong in one glyph or one rule of it is found later, and leaves out only that.
    pub fn parse(data: impl Into<Arc<[u8]>>, index: u32) -> Result<Self, FontError> {
        Self::read(Bytes::Own(data.into()), index)
    }
    /// The same over bytes that are held elsewhere, as those of a file that is mapped. They must not change.
    pub fn over(data: Arc<dyn AsRef<[u8]> + Send + Sync>, index: u32) -> Result<Self, FontError> {
        Self::read(Bytes::Lent(data), index)
    }
    fn read(data: Bytes, index: u32) -> Result<Self, FontError> {
        let d = Data(&data);
        let first = if d.tag(0) == Some(*b"ttcf") {
            if index >= Self::count(&data) { return Err(FontError::BadTable(*b"ttcf")); }
            d.u32(12 + index as usize * 4).ok_or(FontError::Truncated)? as usize
        } else if index == 0 { 0 } else { return Err(FontError::BadTable(*b"ttcf")) };
        let head = d.from(first).ok_or(FontError::Truncated)?;
        if !matches!(&head.tag(0), Some([0, 1, 0, 0] | [b'O', b'T', b'T', b'O'] | [b't', b'r', b'u', b'e'])) {
            return Err(FontError::BadTable(head.tag(0).unwrap_or_default()));
        }
        let mut tables = [(0u32, 0u32); TABLES.len()];
        for i in 0..usize::from(head.u16(4).ok_or(FontError::Truncated)?) {
            let Some(r) = head.part(12 + i * 16, 16) else { break };
            let (Some(tag), Some(at), Some(len)) = (r.tag(0), r.u32(8), r.u32(12)) else { break };
            if let Some(t) = TABLES.iter().position(|t| *t == tag) {
                // A table that is cut off is read as far as it goes.
                if (at as usize) < data.len() {
                    tables[t] = (at, len.min((data.len() - at as usize) as u32));
                }
            }
        }
        let table = |tag: &Tag| part(&data, &tables, tag);
        let missing = |tag: &Tag| FontError::MissingTable(*tag);
        let units = table(b"head").u16(18).ok_or(missing(b"head"))?;
        if units == 0 || units > 16384 {
            return Err(FontError::BadUnitsPerEm);
        }
        let glyphs = table(b"maxp").u16(4).ok_or(missing(b"maxp"))?;
        let advances = table(b"hhea").u16(34).ok_or(missing(b"hhea"))?.min((table(b"hmtx").len() / 4) as u16);
        let map = map_of(table(b"cmap")).unwrap_or_default();
        let axes = vary::axes(table(b"fvar"));
        let cff = Cff::parse(table(b"CFF2"), true).or_else(|| Cff::parse(table(b"CFF "), false));
        let (gsub, gpos) = (Table::parse(table(b"GSUB"), false), Table::parse(table(b"GPOS"), true));
        let place: Arc<[f32]> = Arc::from(&[][..]);
        Ok(Self { file: Arc::new(File { tables, units, glyphs, advances, first: first as u32, map, axes, cff, gsub, gpos, data }), place, palette: 0, id: next_id() })
    }

    /// The ways in which this font can be varied.
    pub fn axes(&self) -> &[Axis] {
        &self.file.axes
    }
    /// The same font at other places on its axes, by their tags, as `wght` and 650. Axes that are not named have their normal value.
    pub fn varied(&self, values: &[(Tag, f32)]) -> Self {
        let mut place = vary::place(&self.file.axes, self.table(b"avar"), values);
        if place.iter().all(|&v| v == 0.0) {
            place.clear();
        }
        Self { file: self.file.clone(), place: place.into(), palette: self.palette, id: next_id() }
    }

    pub(crate) fn table(&self, tag: &Tag) -> Data<'_> {
        part(&self.file.data, &self.file.tables, tag)
    }
    pub(crate) fn has(&self, tag: &Tag) -> bool {
        self.table(tag).len() > 0
    }
    pub(crate) fn place(&self) -> &[f32] {
        &self.place
    }
    pub(crate) fn last_advance(&self) -> Option<u16> {
        self.file.advances.checked_sub(1)
    }
    pub fn units(&self) -> f32 {
        self.file.units.into()
    }
    pub fn glyphs(&self) -> u16 {
        self.file.glyphs
    }
    /// The bytes of one of the font's tables, for what is not read here, as `MATH`.
    pub fn raw(&self, tag: &Tag) -> Option<&[u8]> {
        let d = Data(&self.file.data);
        let head = d.from(self.file.first as usize)?;
        let record = (0..usize::from(head.u16(4)?)).find_map(|k| head.part(12 + k * 16, 16).filter(|r| r.tag(0) == Some(*tag)))?;
        d.part(record.u32(8)? as usize, record.u32(12)? as usize).map(|t| t.0)
    }

    /// One of the font's names by its number in the table `name`, in English where it has that: 1 is its family, 2 its style, 4 both, 6 its
    /// PostScript name, and 16 and 17 a family and a style without the limits of the first two.
    pub fn name(&self, number: u16) -> Option<String> {
        let d = Data(self.raw(b"name")?);
        let text = d.from(d.u16(4)?.into())?;
        let mut best: Option<(u8, String)> = None;
        for i in 0..usize::from(d.u16(2)?) {
            let Some(r) = d.part(6 + i * 12, 12) else { break };
            let field = |i: usize| r.u16(i * 2).unwrap_or(0);
            if field(3) != number { continue; }
            // How good each is: the two of Unicode, in English first, and then Apple's old one.
            let (wide, rank) = match (field(0), field(1), field(2)) {
                (3, 0 | 1 | 10, 0x409) => (true, 4),
                (0, ..) => (true, 3),
                (3, 0 | 1 | 10, _) => (true, 1),
                (1, 0, 0) => (false, 2),
                _ => continue,
            };
            let Some(Data(bytes)) = text.part(field(5).into(), field(4).into()).filter(|_| best.as_ref().is_none_or(|b| b.0 < rank)) else { continue };
            let name = if wide { char::decode_utf16(bytes.chunks_exact(2).map(|b| u16::from_be_bytes([b[0], b[1]]))).map(|c| c.unwrap_or('\u{fffd}')).collect() } else if bytes.is_ascii() { bytes.iter().map(|&b| b as char).collect() } else { continue };
            best = Some((rank, name));
        }
        best.map(|b| b.1)
    }

    /// The glyph of a character, or `None` where the font has none.
    pub fn glyph(&self, c: char) -> Option<u16> {
        self.find(c.into())
    }
    pub(crate) fn find(&self, c: u32) -> Option<u16> {
        let map = self.file.map;
        let d = self.table(b"cmap").from(map.at as usize)?;
        let g = lookup(d, map.format, c);
        let g = if map.symbols { g.or_else(|| lookup(d, map.format, c.checked_add(0xf000).filter(|_| c < 0x100)?)) } else { g };
        g.filter(|&g| g != 0 && g < self.file.glyphs)
    }
    /// The glyph of a character with a variation selector after it. `Some(None)` is the glyph that it has without.
    pub(crate) fn selected(&self, c: u32, selector: u32) -> Option<Option<u16>> {
        let d = self.table(b"cmap").from(self.file.map.selectors as usize).filter(|_| self.file.map.selectors != 0)?;
        let count = d.u32(6)? as usize;
        let at = 10 + 11 * search(count, |i| Some(d.u24(10 + i * 11)?.cmp(&selector)))?;
        if let Some(plain) = d.link32(at + 3) {
            let within = |i: usize| Some((plain.u24(4 + i * 4)?, u32::from(plain.u8(7 + i * 4)?)));
            if search(plain.u32(0)? as usize, |i| within(i).map(|(a, n)| if c < a { core::cmp::Ordering::Greater } else if c > a + n { core::cmp::Ordering::Less } else { core::cmp::Ordering::Equal })).is_some() {
                return Some(None);
            }
        }
        let other = d.link32(at + 7)?;
        let i = search(other.u32(0)? as usize, |i| Some(other.u24(4 + i * 5)?.cmp(&c)))?;
        other.u16(7 + i * 5).filter(|&g| g < self.file.glyphs).map(Some)
    }

    /// How far the pen moves past a glyph, in the font's units.
    pub fn advance(&self, glyph: u16) -> f32 {
        let (hmtx, count) = (self.table(b"hmtx"), self.file.advances);
        let Some(last) = count.checked_sub(1) else { return 0.0 };
        if glyph >= self.file.glyphs {
            return 0.0;
        }
        let plain = hmtx.u16(usize::from(glyph.min(last)) * 4).unwrap_or(0).into();
        if self.place.is_empty() {
            return plain;
        }
        let hvar = self.table(b"HVAR");
        if hvar.len() > 0 {
            let by = vary::mapped(hvar.link32(8), glyph.into()).and_then(|(o, i)| vary::delta(hvar.link32(4)?, o, i, &self.place));
            return plain + by.unwrap_or(0.0);
        }
        glyf::phantoms(self, glyph).map_or(plain, |[left, right]| right - left)
    }

    /// The lines of this font.
    pub fn metrics(&self) -> Metrics {
        let (hhea, os2, post) = (self.table(b"hhea"), self.table(b"OS/2"), self.table(b"post"));
        let mvar = self.table(b"MVAR");
        let by = |tag: &Tag| -> f32 {
            let find = || {
                let (size, count) = (usize::from(mvar.u16(6)?), usize::from(mvar.u16(8)?));
                let at = 12 + size * search(count, |i| Some(mvar.tag(12 + i * size)?.cmp(tag)))?;
                vary::delta(mvar.link16(10)?, mvar.u16(at + 4)?, mvar.u16(at + 6)?, &self.place)
            };
            if self.place.is_empty() { 0.0 } else { find().unwrap_or(0.0) }
        };
        let read = |d: Data, at: usize| f32::from(d.i16(at).unwrap_or(0));
        // The flag says that the typographic lines are the ones to use.
        let typographic = os2.u16(62).is_some_and(|f| f & 0x80 != 0);
        let (ascent, descent, gap) = if typographic || (read(hhea, 4), read(hhea, 6)) == (0.0, 0.0) { (read(os2, 68), read(os2, 70), read(os2, 72)) } else { (read(hhea, 4), read(hhea, 6), read(hhea, 8)) };
        let newer = os2.u16(0).is_some_and(|v| v >= 2);
        let em = self.units();
        let or = |v: f32, other: f32| if v == 0.0 { other } else { v };
        Metrics {
            ascent: ascent + by(b"hasc"),
            descent: descent + by(b"hdsc"),
            gap: gap + by(b"hlgp"),
            x_height: or(if newer { read(os2, 86) + by(b"xhgt") } else { 0.0 }, self.top('x').unwrap_or(em * 0.5)),
            cap_height: or(if newer { read(os2, 88) + by(b"cpht") } else { 0.0 }, self.top('H').unwrap_or(em * 0.7)),
            underline: or(read(post, 8) + by(b"undo"), em * -0.1),
            underline_size: or(read(post, 10) + by(b"unds"), em * 0.05),
            strikeout: or(read(os2, 28) + by(b"stro"), em * 0.3),
            strikeout_size: or(read(os2, 26) + by(b"strs"), em * 0.05),
        }
    }
    fn top(&self, c: char) -> Option<f32> {
        self.bounds(self.glyph(c)?).map(|b| b[3])
    }
    /// What Apple's table `trak` adds after every glyph at a size in points, in the font's units: large text is set closer.
    pub fn tracking(&self, size: f32) -> f32 {
        let read = || {
            let t = self.table(b"trak");
            let d = t.link16(6)?;
            let (tracks, sizes) = (usize::from(d.u16(0)?), usize::from(d.u16(2)?));
            let list = t.from(d.u32(4)? as usize)?;
            let values = (0..tracks).find(|i| d.i32(8 + i * 8) == Some(0)).and_then(|i| t.from(d.u16(14 + i * 8)?.into()))?;
            let at = |i: usize| Some((list.fixed(i * 4)?, f32::from(values.i16(i * 2)?)));
            let mut last = at(0)?;
            for i in 0..sizes {
                let next = at(i)?;
                if size <= next.0 {
                    let wide = next.0 - last.0;
                    return Some(if wide > 0.0 && size > last.0 { last.1 + (next.1 - last.1) * (size - last.0) / wide } else { next.1 });
                }
                last = next;
            }
            Some(last.1)
        };
        read().unwrap_or(0.0)
    }
    /// The box around a glyph's points: left, bottom, right, and top. `None` for one that has nothing to draw.
    pub fn bounds(&self, glyph: u16) -> Option<[f32; 4]> {
        let mut path = Path::new();
        self.outline(glyph.into(), &mut path).ok()?;
        let mut all: Option<[f32; 4]> = None;
        let mut add = |p: [f32; 2]| {
            let b = all.get_or_insert([p[0], p[1], p[0], p[1]]);
            *b = [b[0].min(p[0]), b[1].min(p[1]), b[2].max(p[0]), b[3].max(p[1])];
        };
        for step in &path.steps {
            use libfont::path::Step::*;
            match *step {
                Move(a) | Line(a) => add(a),
                Quad(a, b) => { add(a); add(b) }
                Cubic(a, b, c) => { add(a); add(b); add(c) }
                Close => {}
            }
        }
        all
    }
}

impl Outlines for Face {
    fn id(&self) -> u64 {
        self.id
    }
    fn em(&self) -> f32 {
        self.units()
    }
    fn outline(&self, glyph: u32, path: &mut Path) -> Result<(), FontError> {
        let glyph = u16::try_from(glyph).ok().filter(|&g| g < self.file.glyphs).ok_or(FontError::GlyphOutOfRange)?;
        match &self.file.cff {
            Some(cff) => {
                let data = if cff.second { self.table(b"CFF2") } else { self.table(b"CFF ") };
                cff.outline(data, glyph, &self.place, path).ok_or(FontError::BadGlyph)
            }
            None => glyf::outline(self, glyph, path),
        }
    }
    fn has_colors(&self) -> bool {
        self.is_colored()
    }
    fn color(&self, glyph: u32, pixels: f32, ink: libfont::color::Color) -> Option<libfont::color::Colored<'_>> {
        u16::try_from(glyph).ok().filter(|&g| g < self.file.glyphs && self.is_colored()).and_then(|g| self.colored(g, pixels, ink))
    }
}
impl core::fmt::Debug for Face {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "Face({} glyphs, {:?})", self.file.glyphs, self.place)
    }
}

fn part<'a>(data: &'a [u8], tables: &[(u32, u32); TABLES.len()], tag: &Tag) -> Data<'a> {
    let (at, len) = TABLES.iter().position(|t| t == tag).map_or((0, 0), |i| tables[i]);
    Data(data).part(at as usize, len as usize).unwrap_or_default()
}

/// Choose the map of characters: whole Unicode before its first 65,536 characters, and that before symbols.
fn map_of(cmap: Data) -> Option<Map> {
    let (mut best, mut map) = (0, Map::default());
    for i in 0..usize::from(cmap.u16(2)?) {
        let Some((platform, encoding, at)) = (|| Some((cmap.u16(4 + i * 8)?, cmap.u16(6 + i * 8)?, cmap.u32(8 + i * 8)?)))() else { break };
        let Some(format) = cmap.u16(at as usize) else { continue };
        if format == 14 {
            map.selectors = at;
            continue;
        }
        let good = match (platform, encoding) {
            (3, 10) => 7,
            (0, 4 | 6) => 6,
            (3, 1) => 5,
            (0, _) => 4,
            (3, 0) => 3,
            (1, 0) => 1,
            _ => 0,
        };
        if good > best && matches!(format, 0 | 4 | 6 | 10 | 12 | 13) {
            best = good;
            map = Map { at, format: format as u8, symbols: good == 3, ..map };
        }
    }
    Some(map)
}

fn lookup(d: Data, format: u8, c: u32) -> Option<u16> {
    use core::cmp::Ordering::*;
    match format {
        0 => d.u8(6 + usize::try_from(c).ok().filter(|&c| c < 256)?).map(u16::from),
        4 => {
            let c = u16::try_from(c).ok()?;
            let count = usize::from(d.u16(6)? / 2);
            let (ends, starts) = (14, 16 + count * 2);
            // The first segment that ends at or after the character.
            let (mut low, mut high) = (0, count);
            while low < high {
                let middle = (low + high) / 2;
                if d.u16(ends + middle * 2)? < c { low = middle + 1 } else { high = middle }
            }
            let start = d.u16(starts + low * 2).filter(|_| low < count)?;
            let by = d.u16(starts + (count + low) * 2)?;
            let at = starts + (count * 2 + low) * 2;
            match (c.checked_sub(start)?, d.u16(at)?) {
                (_, 0) => Some(c.wrapping_add(by)),
                (n, offset) => match d.u16(at + usize::from(offset) + usize::from(n) * 2)? {
                    0 => None,
                    g => Some(g.wrapping_add(by)),
                },
            }
        }
        6 => d.u16(10 + 2 * c.checked_sub(d.u16(6)?.into()).filter(|&n| n < d.u16(8).unwrap_or(0).into())? as usize),
        10 => d.u16(20 + 2 * c.checked_sub(d.u32(12)?).filter(|&n| n < d.u32(16).unwrap_or(0))? as usize),
        _ => {
            let at = |i: usize| 16 + i * 12;
            let i = search(d.u32(12)? as usize, |i| Some(if d.u32(at(i) + 4)? < c { Less } else if d.u32(at(i))? > c { Greater } else { Equal }))?;
            let first = d.u32(at(i) + 8)?;
            u16::try_from(if format == 12 { first.checked_add(c - d.u32(at(i))?)? } else { first }).ok()
        }
    }
}
