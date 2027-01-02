//! Glyphs at a quarter of a pixel, by their numbers and places, and paths filled with any paint.
//!
//! The coverage of each glyph is made once for a font, a size, and one of the quarters of a pixel that it may begin at,
//! and kept in pages that all fonts share. There are `PAGES` of them at most: when all are full, the one that was not
//! drawn from for the longest time is emptied. A glyph that is larger than `LARGE` is not kept. One that cannot be made is
//! left out, and what is drawn with it is as it would be without. `broken` says whether that is remembered.

use super::*;
use alloc::collections::BTreeMap;
use libfont::path::{Outlines, Path};
use crate::matrix;
use crate::paint::{self, Fill, Rgba, Style};
use crate::surface::pixel;

/// Where a glyph is drawn: its origin on the baseline, in the units of the surface's matrix.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Glyph {
    pub id: u32,
    pub x: f32,
    pub y: f32,
}

/// The side of a page, in pixels of four bytes.
pub const PAGE: usize = 1024;
/// The most pages: 64 MiB.
pub const PAGES: usize = 16;
/// The largest side of a glyph that is kept.
const LARGE: i64 = 256;
/// The quarters of a pixel.
const PHASES: f64 = 4.0;

/// A font at a size, turn, and slant: the bits of the matrix from its units to pixels.
type Strike = (u64, [u32; 4]);
/// Where a glyph is kept, and its box from the whole pixel of its origin.
#[derive(Clone, Copy)]
struct Kept { page: usize, x: u16, y: u16, w: u16, h: u16, left: i32, top: i32 }
/// A row of glyphs in a page.
struct Shelf { y: usize, height: usize, x: usize }
struct Page { target: Arc<Surface>, shelves: Vec<Shelf>, next: usize, used: u64, drawn: bool, holds: Vec<(Strike, u32)> }

#[derive(Default)]
struct Cache {
    strikes: BTreeMap<Strike, BTreeMap<u32, Option<Kept>>>,
    pages: Vec<Page>,
    /// The draws so far.
    clock: u64,
    losses: u64,
    glyphs: usize,
}
static CACHE: Slot<Option<Cache>> = Slot::new(None);

/// What the glyphs take that are kept: how many, and the bytes of their pages.
pub fn kept() -> (usize, usize) {
    let held = CACHE.hold(device::pid(), |_| None);
    held.as_ref().map_or((0, 0), |c| (c.glyphs, c.pages.len() * PAGE * PAGE * 4))
}
/// Let go of them all.
pub fn forget() {
    *CACHE.hold(device::pid(), |_| None) = None;
}

/// Spaces, and glyphs that are broken, are remembered too, so the strikes that hold nothing else are bounded by this.
const STRIKES: usize = 4096;

impl Cache {
    fn get(&mut self, strike: &Strike, key: u32) -> Option<Option<Kept>> {
        let kept = *self.strikes.get(strike)?.get(&key)?;
        if let Some(k) = kept { self.pages[k.page].used = self.clock; }
        Some(kept)
    }
    fn put(&mut self, strike: Strike, key: u32, kept: Option<Kept>) {
        if self.strikes.len() >= STRIKES && !self.strikes.contains_key(&strike) {
            self.strikes.retain(|_, s| s.values().any(Option::is_some));
        }
        if let Some(k) = &kept { self.pages[k.page].holds.push((strike, key)); self.glyphs += 1; }
        self.strikes.entry(strike).or_default().insert(key, kept);
    }
    /// A place of `w` by `h` in a page that `now` may use, or None where each page has something that `now` still draws.
    fn place(&mut self, w: usize, h: usize, run: &mut Run) -> Result<Option<(usize, usize, usize)>, Error> {
        // Heights in steps, so that a shelf serves many.
        let tall = h.next_multiple_of(if h < 32 { 4 } else { 16 });
        for (i, page) in self.pages.iter_mut().enumerate() {
            if let Some((x, y)) = page.place(w, tall) { return Ok(Some((i, x, y))); }
        }
        if self.pages.len() < PAGES {
            let mut page = Page { target: Arc::new(target(PAGE, PAGE)?), shelves: Vec::new(), next: 0, used: self.clock, drawn: false, holds: Vec::new() };
            let at = page.place(w, tall);
            self.pages.push(page);
            return Ok(at.map(|(x, y)| (self.pages.len() - 1, x, y)));
        }
        let Some((oldest, page)) = self.pages.iter_mut().enumerate().min_by_key(|(_, p)| p.used) else { return Ok(None) };
        if page.used >= self.clock { return Ok(None); }
        for (strike, key) in page.holds.drain(..) {
            self.glyphs -= 1;
            if let Some(s) = self.strikes.get_mut(&strike) {
                s.remove(&key);
                if s.is_empty() { self.strikes.remove(&strike); }
            }
        }
        (page.next, page.used) = (0, self.clock);
        page.shelves.clear();
        let whole = Region { target: page.target.clone(), x: 0, y: 0 };
        run.banded(&whole, [0, 0, PAGE as i32, PAGE as i32], 1, Draw::Solid(0));
        Ok(page.place(w, tall).map(|(x, y)| (oldest, x, y)))
    }
}
impl Page {
    fn place(&mut self, w: usize, tall: usize) -> Option<(usize, usize)> {
        let shelf = self.shelves.iter_mut().filter(|s| s.height >= tall && s.height <= tall + tall / 2 && s.x + w <= PAGE).min_by_key(|s| s.height);
        let shelf = match shelf {
            Some(s) => s,
            None if self.next + tall <= PAGE && w <= PAGE => {
                self.shelves.push(Shelf { y: self.next, height: tall, x: 0 });
                self.next += tall;
                self.shelves.last_mut()?
            }
            None => return None,
        };
        let at = (shelf.x, shelf.y);
        shelf.x += w;
        self.drawn = true;
        Some(at)
    }
}

/// The box of `lines` in whole pixels.
fn around(lines: &[LineSegment]) -> Option<Box64> {
    let first = lines.first()?;
    let (mut a, mut b) = ([first.x0, first.y0], [first.x0, first.y0]);
    for l in lines {
        for (x, y) in [(l.x0, l.y0), (l.x1, l.y1)] {
            a = [a[0].min(x), a[1].min(y)];
            b = [b[0].max(x), b[1].max(y)];
        }
    }
    let out = Box64 { x0: pixel(matrix::floor(a[0].into())), y0: pixel(matrix::floor(a[1].into())), x1: pixel(matrix::ceil(b[0].into())), y1: pixel(matrix::ceil(b[1].into())) };
    (!out.is_empty()).then_some(out)
}
fn shifted(lines: &mut [LineSegment], x: i64, y: i64) {
    let (x, y) = (x as f32, y as f32);
    for l in lines { (l.x0, l.x1, l.y0, l.y1) = (l.x0 - x, l.x1 - x, l.y0 - y, l.y1 - y); }
}

/// Draw glyphs of one font and size in one color, each at its own place to a quarter of a pixel. Level text has its
/// baseline on a whole pixel, as all text here has, and turned or slanted text a quarter of a pixel down too. Glyphs that
/// are broken are left out, and those that have colors of their own, as emoji, are drawn in them. One that the device had no
/// memory for is left out of this frame alone.
pub fn draw_glyphs(fb: &mut Surface, font: &dyn Outlines, size: f32, glyphs: &[Glyph], color: impl Into<Rgba>) {
    let em = font.em();
    let Some(color) = inked(color.into()) else { return };
    if !(size > 0.0 && size < 65_536.0) || !(em > 0.0) { return; }
    let m = fb.matrix();
    let scale = f64::from(size) / f64::from(em);
    // From the font's units, where y goes up, to pixels.
    let [a, b, c, d, _, _] = m.0;
    let turn = [(a * scale) as f32, (-c * scale) as f32, (b * scale) as f32, (-d * scale) as f32];
    if turn.iter().any(|v| !v.is_finite()) || (a * d - b * c) == 0.0 { return; }
    let strike: Strike = (font.id(), turn.map(f32::to_bits));
    let level = m.is_level();
    let clip = fb.clip_box();
    if clip.is_empty() { return; }
    let plain;
    let glyphs = if gpu::paints() && font.has_colors() {
        plain = crate::colored::draw(fb, font, size, glyphs, color);
        &plain[..]
    } else { glyphs };
    // Nothing of a glyph is farther from its origin than some ems.
    let reach = 4.0 * f64::from(size) * matrix::sqrt((a * a + b * b).max(c * c + d * d)) + 2.0;
    let near = |x: f64, y: f64| x > clip.x0 as f64 - reach && x < clip.x1 as f64 + reach && y > clip.y0 as f64 - reach && y < clip.y1 as f64 + reach;

    let mut held = CACHE.hold(device::pid(), |_| None);
    let losses = device::losses();
    if held.as_ref().is_none_or(|c| c.losses != losses) { *held = Some(Cache { losses, ..Cache::default() }); }
    let Some(cache) = held.as_mut() else { return };
    cache.clock += 1;
    let mut made = Made::default();
    let (mut path, mut lines) = (Path::new(), Vec::new());
    for g in glyphs {
        let [x, y] = m.apply(g.x.into(), g.y.into());
        if !near(x, y) { continue; }
        let split = |v: f64| {
            let quarters = pixel(matrix::floor(v * PHASES + 0.5));
            (quarters.div_euclid(PHASES as i64), quarters.rem_euclid(PHASES as i64) as u32)
        };
        let ((px, qx), (py, qy)) = (split(x), if level { (pixel(matrix::floor(y + 0.5)), 0) } else { split(y) });
        // Glyph numbers of OpenType have 16 bits. 24 are let through.
        if g.id >= 1 << 24 { continue; }
        let key = g.id << 4 | qy << 2 | qx;
        let kept = match cache.get(&strike, key) {
            Some(kept) => kept,
            None => {
                path.clear();
                lines.clear();
                let at = |q: u32| q as f32 / PHASES as f32;
                let to = [turn[0], turn[1], at(qx), turn[2], turn[3], at(qy)];
                if let Err(e) = font.outline(g.id, &mut path).and_then(|()| path.flatten(&to, &mut lines)) {
                    left_out(fb, cache, strike, key, &e);
                    continue;
                }
                match around(&lines) {
                    None => { cache.put(strike, key, None); None }
                    Some(b) if b.x1 - b.x0 > LARGE || b.y1 - b.y0 > LARGE => {
                        // Too large to keep: only what is to be seen of it is made.
                        let seen = Box64 { x0: b.x0 + px, y0: b.y0 + py, x1: b.x1 + px, y1: b.y1 + py }.intersect(&clip);
                        if seen.is_empty() { continue; }
                        shifted(&mut lines, seen.x0 - px, seen.y0 - py);
                        if let Err(e) = made.once(&lines, seen, false) { left_out(fb, cache, strike, key, &e); }
                        continue;
                    }
                    Some(b) => {
                        let (w, h) = ((b.x1 - b.x0) as usize, (b.y1 - b.y0) as usize);
                        shifted(&mut lines, b.x0, b.y0);
                        if let Err(e) = admit(&lines, w, h) { left_out(fb, cache, strike, key, &e); continue; }
                        let mut place = cache.place(w, h, &mut made.run);
                        if let Ok(None) = place {
                            // This one text needs every page: what it has so far is drawn, and they are free again.
                            if let Err(e) = made.draw(fb, color) {
                                broken(fb, &e);
                                *held = None;
                                return;
                            }
                            cache.clock += 1;
                            place = cache.place(w, h, &mut made.run);
                        }
                        match place {
                            Ok(Some((page, x, y))) => {
                                let region = Region { target: cache.pages[page].target.clone(), x, y };
                                if let Err(e) = made.run.spans(&lines, w, h, &region) { left_out(fb, cache, strike, key, &e); continue; }
                                let kept = Kept { page, x: x as u16, y: y as u16, w: w as u16, h: h as u16, left: b.x0 as i32, top: b.y0 as i32 };
                                cache.put(strike, key, Some(kept));
                                cache.pages[page].used = cache.clock;
                                Some(kept)
                            }
                            Ok(None) => continue,
                            Err(e) => { left_out(fb, cache, strike, key, &e); continue; }
                        }
                    }
                }
            }
        };
        let Some(k) = kept else { continue };
        let whole = Box64::wide(px + i64::from(k.left), py + i64::from(k.top), k.w.into(), k.h.into());
        let seen = whole.intersect(&clip);
        if seen.is_empty() { continue; }
        made.draws.push((cache.pages[k.page].target.clone(), [i64::from(k.x) + seen.x0 - whole.x0, i64::from(k.y) + seen.y0 - whole.y0], seen));
    }
    if let Err(e) = made.draw(fb, color) {
        // Nobody knows which of the kept ones are in their pages.
        broken(fb, &e);
        *held = None;
    }
}

/// The color that the device draws for one with alpha, or none where nothing of it is to be seen.
fn inked(color: Rgba) -> Option<Rgba> {
    if gpu::paints() { (color.a > 0).then_some(color) } else { crate::plain::ink(color, 255) }
}

/// Whether a glyph that failed for this is broken, or wants too much, so that it is not asked for again. Everything that is
/// kept of glyphs asks here. What the device refuses, for want of memory or for another reason of its own, says nothing of the
/// glyph: then nothing is kept, and the next frame draws it. A device that is lost is an error of the surface too, as all of it
/// has to be drawn again.
pub(crate) fn broken(fb: &mut Surface, why: &Error) -> bool {
    let Error::Device(e) = why else { return true };
    if device::lost(*e) { fb.fail(*e); }
    false
}
fn left_out(fb: &mut Surface, cache: &mut Cache, strike: Strike, key: u32, why: &Error) {
    if broken(fb, why) { cache.put(strike, key, None); }
}

/// Coverage that is being made, and what is then drawn from it: a target, the first texel, and the box on the surface.
#[derive(Default)]
struct Made { run: Run, draws: Vec<(Arc<Surface>, [i64; 2], Box64)>, solid: Vec<Box64> }

/// The side of a tile: a large path is rasterized only in those that its edges go through.
const TILE: usize = 32;
/// The lines of all tiles together.
const MOST_LINES: Price = Price(8 << 20);

/// The tiles of a path, whose lines have their place in `w` by `h` pixels: in each row the boxes that an edge goes
/// through, with the numbers of the lines that reach into that row, and the boxes that are inside altogether.
#[allow(clippy::type_complexity)]
fn tiles(lines: &[LineSegment], w: usize, h: usize, even_odd: bool) -> (Vec<(Box64, usize)>, Vec<Vec<u32>>, Vec<Box64>) {
    let (columns, rows) = (w.div_ceil(TILE), h.div_ceil(TILE));
    let side = TILE as f32;
    let mut touched = vec![false; columns * rows];
    let mut reach: Vec<Vec<u32>> = vec![Vec::new(); rows];
    for (i, l) in lines.iter().enumerate() {
        let (a, b) = if l.y0 < l.y1 { ([l.x0, l.y0], [l.x1, l.y1]) } else { ([l.x1, l.y1], [l.x0, l.y0]) };
        if b[1] <= 0.0 || a[1] >= h as f32 { continue; }
        // A little more than it touches, for the rounding of what follows.
        const MORE: f32 = 0.5;
        let first = ((a[1] - MORE).max(0.0) / side) as usize;
        let last = (((b[1] + MORE) / side) as usize).min(rows - 1);
        // One that is nearly level counts for all of its length.
        let level = b[1] - a[1] < 1.0;
        let along = if level { 0.0 } else { (b[0] - a[0]) / (b[1] - a[1]) };
        for row in first..=last {
            reach[row].push(i as u32);
            let at = |y: f32| (a[0] + (y.max(a[1]).min(b[1]) - a[1]) * along).max(a[0].min(b[0])).min(a[0].max(b[0]));
            let (p, q) = if level { (a[0], b[0]) } else { (at(row as f32 * side - MORE), at((row + 1) as f32 * side + MORE)) };
            let (low, high) = (p.min(q) - MORE, p.max(q) + MORE);
            if high < 0.0 || low >= w as f32 { continue; }
            let low = (low.max(0.0) / side) as usize;
            let high = ((high / side) as usize).min(columns - 1);
            touched[row * columns + low..=row * columns + high].fill(true);
        }
    }
    let (mut edges, mut solid) = (Vec::new(), Vec::new());
    let mut crossings: Vec<(f32, i32)> = Vec::new();
    for row in 0..rows {
        let (top, bottom) = (row * TILE, ((row + 1) * TILE).min(h));
        let y = top as f32 + 0.5 * (bottom - top) as f32 + 0.003;
        crossings.clear();
        for l in reach[row].iter().map(|&i| &lines[i as usize]) {
            if (l.y0 <= y) != (l.y1 <= y) {
                crossings.push((l.x0 + (y - l.y0) / (l.y1 - l.y0) * (l.x1 - l.x0), if l.y1 > l.y0 { 1 } else { -1 }));
            }
        }
        crossings.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
        let (mut next, mut winding) = (0, 0i32);
        // What the tiles so far are, and where that began.
        let (mut kind, mut from) = (0, 0);
        for column in 0..=columns {
            let now = if column == columns { 0 } else if touched[row * columns + column] { 1 } else {
                let x = (column * TILE) as f32 + 0.5 * side;
                while next < crossings.len() && crossings[next].0 < x { winding += crossings[next].1; next += 1; }
                let inside = if even_odd { next % 2 == 1 } else { winding != 0 };
                if inside { 2 } else { 0 }
            };
            if now == kind && column < columns { continue; }
            let b = Box64 { x0: from as i64, y0: top as i64, x1: (column * TILE).min(w) as i64, y1: bottom as i64 };
            match kind { 1 => edges.push((b, row)), 2 => solid.push(b), _ => {} }
            (kind, from) = (now, column * TILE);
        }
    }
    (edges, reach, solid)
}

impl Made {
    /// Coverage of a large path that is drawn once, over `seen`: only along its edges.
    fn large(&mut self, lines: &[LineSegment], seen: Box64, even_odd: bool) -> Result<(), Error> {
        let (w, h) = ((seen.x1 - seen.x0) as usize, (seen.y1 - seen.y0) as usize);
        // The lines that reach into each row of tiles are looked at for each tile of it.
        let far = h as f32 + 1.0;
        let rows: Price = lines.iter().map(|l| Price(((l.y0.clamp(-1.0, far) - l.y1.clamp(-1.0, far)).abs() / TILE as f32) as u64 + 2)).sum();
        if rows > MOST_LINES { return Err(Error::GlyphTooExpensive); }
        let (edges, reach, solid) = tiles(lines, w, h, even_odd);
        if edges.iter().map(|e| Price(reach[e.1].len() as u64)).sum::<Price>() > MOST_LINES { return Err(Error::GlyphTooExpensive); }
        self.solid.extend(solid.iter().map(|b| b.moved(seen.x0, seen.y0)));
        if edges.is_empty() { return Ok(()); }
        // All of them in one piece of a target, in rows of a tile's height.
        let wide = edges.iter().map(|e| (e.0.x1 - e.0.x0) as usize).max().unwrap_or(1).max(2048);
        let (mut x, mut y) = (0, 0);
        let places: Vec<(usize, usize)> = edges.iter().map(|(b, _)| {
            let w = (b.x1 - b.x0) as usize;
            if x + w > wide { (x, y) = (0, y + TILE); }
            let at = (x, y);
            x += w;
            at
        }).collect();
        let whole = region(0, wide, y + TILE)?;
        let mut near: Vec<LineSegment> = Vec::new();
        for ((b, row), (x, y)) in edges.iter().zip(places) {
            let (w, h) = ((b.x1 - b.x0) as usize, (b.y1 - b.y0) as usize);
            near.clear();
            near.extend(reach[*row].iter().map(|&i| lines[i as usize]));
            shifted(&mut near, b.x0, b.y0);
            admit(&near, w, h)?;
            let (x, y) = (whole.x + x, whole.y + y);
            self.run.filled(&near, w, h, &Region { target: whole.target.clone(), x, y }, even_odd)?;
            self.draws.push((whole.target.clone(), [x as i64, y as i64], b.moved(seen.x0, seen.y0)));
        }
        Ok(())
    }
    /// Coverage of `lines` that is drawn once, over `seen`.
    fn once(&mut self, lines: &[LineSegment], seen: Box64, even_odd: bool) -> Result<(), Error> {
        let (w, h) = ((seen.x1 - seen.x0) as usize, (seen.y1 - seen.y0) as usize);
        admit(lines, w, h)?;
        let region = region(0, w, h)?;
        self.run.filled(lines, w, h, &region, even_odd)?;
        self.draws.push((region.target.clone(), [region.x as i64, region.y as i64], seen));
        Ok(())
    }
    /// Make it and draw it. Nothing is drawn where the device refused to make it.
    fn draw(&mut self, fb: &mut Surface, color: Rgba) -> Result<(), Error> {
        let run = core::mem::take(&mut self.run);
        let draws = core::mem::take(&mut self.draws);
        run.send()?;
        let solid = core::mem::take(&mut self.solid);
        if let Some(whole) = solid.iter().copied().reduce(|a, b| a.union(&b)) {
            if color.a == 255 {
                let boxes: Vec<[i32; 4]> = solid.iter().map(|b| b.corners()).collect();
                work::add(boxes.len() as u64);
                fb.submit(|c| c.solid(color.word(), &boxes));
            } else {
                fb.draw(pipeline::SOLID_OVER, color.word(), 0, steps(pipeline::SOLID_OVER), solid.into_iter().map(|b| (b, [0; 16])));
            }
            fb.mark(whole);
        }
        // The older pipeline takes coverage from a target for each channel, which are all the same here.
        let (pipe, channels) = if gpu::paints() { (pipeline::COVERAGE_OVER, 0) } else { (pipeline::COVERAGE, 1) };
        // A target lives until its draw is made: nothing else may have it any more.
        let mut left: Vec<_> = draws.iter().collect();
        while let Some(page) = left.first().map(|d| d.0.handle()) {
            let (mut parts, mut later, mut whole): (Vec<(Box64, [u32; 16])>, Vec<_>, Box64) = (Vec::new(), Vec::new(), Box64::EMPTY);
            for d in left {
                // Where a device mixes one draw's pixels in any order, two that meet are two draws.
                let meets = !gpu::BLENDS_IN_ORDER && (parts.len() >= 256 || parts.iter().any(|p| !p.0.intersect(&d.2).is_empty()));
                if d.0.handle() != page || meets { later.push(d); continue; }
                parts.push((d.2, params(&[d.2.x0, d.2.y0, d.1[0], d.1[1], channels])));
                whole = if whole.is_empty() { d.2 } else { whole.union(&d.2) };
            }
            fb.draw(pipe, color.word(), page, steps(pipe), parts);
            fb.mark(whole);
            left = later;
        }
        Ok(())
    }
}

/// Which parts of a path that crosses itself are inside.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Rule {
    #[default]
    NonZero,
    EvenOdd,
}

/// Fill a path, whose contours are all closed, with any paint and smooth edges. One color with a plain style is drawn as
/// a glyph is. Everything else goes through a group of the path's own box.
///
/// An error says that nothing of the path was drawn: it has more than 65,536 lines after its curves are cut into them, or a number that
/// is not finite (`GlyphTooComplex`), or it wants more work or room than there is (`GlyphTooExpensive`). What the device
/// refused is an error of the surface too.
pub fn fill_path(fb: &mut Surface, path: &Path, rule: Rule, fill: Fill<'_>, style: Style) -> Result<(), Error> {
    let done = filled(fb, path, rule, fill, style);
    if let Err(Error::Device(e)) = done { fb.fail(e); }
    done
}

fn filled(fb: &mut Surface, path: &Path, rule: Rule, fill: Fill<'_>, style: Style) -> Result<(), Error> {
    let [a, b, c, d, e, f] = fb.matrix().0;
    let to = [a, c, e, b, d, f].map(|v| v as f32);
    let mut lines = Vec::new();
    path.flatten(&to, &mut lines)?;
    let Some(seen) = around(&lines).map(|b| b.intersect(&fb.clip_box())).filter(|b| !b.is_empty()) else { return Ok(()) };
    shifted(&mut lines, seen.x0, seen.y0);
    let once = |fb: &mut Surface, color: Rgba| {
        let Some(color) = inked(color) else { return Ok(()) };
        let mut made = Made::default();
        let large = Price::pixels(&seen) > Price(128 * 128);
        if large { made.large(&lines, seen, rule == Rule::EvenOdd) } else { made.once(&lines, seen, rule == Rule::EvenOdd) }?;
        made.draw(fb, color)
    };
    if let (Fill::Color(color), true) = (fill, style == Style::PLAIN) {
        return once(fb, color);
    }
    if style.opacity == 0 { return Ok(()); }
    if !fb.has_room(seen.x1 - seen.x0, seen.y1 - seen.y0) {
        // No room for the paint and a mask: one color has to do.
        let color = match fill {
            Fill::Color(color) => color,
            Fill::Linear { stops, .. } | Fill::Radial { stops, .. } | Fill::Conic { stops, .. } => stops.get(stops.len() / 2).map_or(Rgba::new(0, 0, 0, 0), |s| s.color),
            Fill::Picture { .. } => return Err(Error::GlyphTooExpensive),
        };
        if style.blend >= paint::blend::KEEP { return Err(Error::GlyphTooExpensive); }
        return once(fb, Rgba { a: ((u32::from(color.a) * u32::from(style.opacity) + 127) / 255) as u8, ..color });
    }
    let bounds = crate::surface::Rect { x: seen.x0 as i32, y: seen.y0 as i32, w: (seen.x1 - seen.x0) as i32, h: (seen.y1 - seen.y0) as i32 };
    fb.complete(bounds, style, |layer| {
        // The paint over all of it, in the matrix's own units, and then only as much as the path has of each pixel.
        if let Fill::Color(_) = fill { layer.replace_matrix(matrix::Matrix::IDENTITY); }
        let back = layer.matrix().inverse().ok_or(Error::GlyphTooComplex)?;
        let (x0, y0) = (f64::from(bounds.x) - 1.0, f64::from(bounds.y) - 1.0);
        let (x1, y1) = (x0 + f64::from(bounds.w) + 2.0, y0 + f64::from(bounds.h) + 2.0);
        let p = [back.apply(x0, y0), back.apply(x1, y0), back.apply(x1, y1), back.apply(x0, y1)];
        let ends = |i: usize| p.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), p| (a.min(p[i]), b.max(p[i])));
        let ((x0, x1), (y0, y1)) = (ends(0), ends(1));
        let area = paint::Area::new(x0 as f32, y0 as f32, (x1 - x0) as f32, (y1 - y0) as f32);
        // So much smaller than a pixel that the box has no numbers in the paint's units.
        if !area.good() { return Err(Error::GlyphTooComplex); }
        paint::fill_with(layer, area, paint::Corners::SQUARE, fill, Style::PLAIN);
        layer.complete(bounds, Style::blend(paint::blend::KEEP), |mask| once(mask, Rgba::new(0, 0, 0, 255)))
    })
}
