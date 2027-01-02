//! Paths of lines and curves, and what gives a glyph's outline as one.

use alloc::vec::Vec;

use crate::error::FontError;
use crate::outline::{LineSegment, Outline, MAX_SEGMENTS};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Step {
    Move([f32; 2]),
    Line([f32; 2]),
    /// By one control point to the end.
    Quad([f32; 2], [f32; 2]),
    /// By two control points to the end.
    Cubic([f32; 2], [f32; 2], [f32; 2]),
    Close,
}

/// Contours of lines and curves. Where one is filled, every contour is closed.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Path {
    pub steps: Vec<Step>,
}

/// Curves are cut so that no line is farther than this from them, in pixels.
const TOLERANCE: f32 = 0.04;
/// The lines that one curve may become.
const PARTS: f32 = 256.0;

impl Path {
    pub const fn new() -> Self {
        Self { steps: Vec::new() }
    }
    pub fn clear(&mut self) {
        self.steps.clear();
    }
    pub fn move_to(&mut self, x: f32, y: f32) -> &mut Self {
        self.steps.push(Step::Move([x, y]));
        self
    }
    pub fn line_to(&mut self, x: f32, y: f32) -> &mut Self {
        self.steps.push(Step::Line([x, y]));
        self
    }
    pub fn quad_to(&mut self, cx: f32, cy: f32, x: f32, y: f32) -> &mut Self {
        self.steps.push(Step::Quad([cx, cy], [x, y]));
        self
    }
    pub fn cubic_to(&mut self, c: [f32; 2], d: [f32; 2], to: [f32; 2]) -> &mut Self {
        self.steps.push(Step::Cubic(c, d, to));
        self
    }
    pub fn close(&mut self) -> &mut Self {
        self.steps.push(Step::Close);
        self
    }
    /// A closed contour through `points`.
    pub fn polygon(points: &[[f32; 2]]) -> Self {
        let mut steps: Vec<Step> = points.iter().enumerate().map(|(i, &p)| if i == 0 { Step::Move(p) } else { Step::Line(p) }).collect();
        steps.push(Step::Close);
        Self { steps }
    }

    /// Put every point through `m`: `x' = m0 x + m1 y + m2` and `y' = m3 x + m4 y + m5`.
    pub fn transform(&mut self, m: &[f32; 6]) {
        let at = |p: &mut [f32; 2]| *p = [m[0] * p[0] + m[1] * p[1] + m[2], m[3] * p[0] + m[4] * p[1] + m[5]];
        for step in &mut self.steps {
            match step {
                Step::Move(a) | Step::Line(a) => at(a),
                Step::Quad(a, b) => { at(a); at(b) }
                Step::Cubic(a, b, c) => { at(a); at(b); at(c) }
                Step::Close => {}
            }
        }
    }

    /// Add the path's contours, all closed, to `out` as lines, after `m` (see `transform`) brought them to pixels.
    pub fn flatten(&self, m: &[f32; 6], out: &mut Vec<LineSegment>) -> Result<(), FontError> {
        let at = |p: [f32; 2]| [m[0] * p[0] + m[1] * p[1] + m[2], m[3] * p[0] + m[4] * p[1] + m[5]];
        let mut line = |a: [f32; 2], b: [f32; 2]| {
            if a == b {
                return Ok(());
            }
            if out.len() >= MAX_SEGMENTS || !(a[0] + a[1] + b[0] + b[1]).is_finite() {
                return Err(FontError::GlyphTooComplex);
            }
            out.push(LineSegment { x0: a[0], y0: a[1], x1: b[0], y1: b[1] });
            Ok(())
        };
        // How far the middle of three points is from the line between the others, doubled.
        let bend = |a: [f32; 2], b: [f32; 2], c: [f32; 2]| {
            let (x, y) = (a[0] - 2.0 * b[0] + c[0], a[1] - 2.0 * b[1] + c[1]);
            x.abs() + y.abs()
        };
        let parts = |n2: f32| {
            let mut n = 1.0;
            while n * n < n2 && n < PARTS { n += 1.0; }
            n
        };
        let (mut first, mut last) = ([0.0; 2], [0.0; 2]);
        for step in &self.steps {
            crate::work::add(1);
            match *step {
                Step::Move(p) => {
                    line(last, first)?;
                    first = at(p);
                    last = first;
                }
                Step::Line(p) => {
                    let p = at(p);
                    line(last, p)?;
                    last = p;
                }
                Step::Quad(c, p) => {
                    let (a, c, p) = (last, at(c), at(p));
                    let n = parts(bend(a, c, p) / (4.0 * TOLERANCE));
                    let mut i = 1.0;
                    while i <= n {
                        let t = i / n;
                        let u = 1.0 - t;
                        let q = if i == n { p } else { [0, 1].map(|k| u * u * a[k] + 2.0 * u * t * c[k] + t * t * p[k]) };
                        line(last, q)?;
                        last = q;
                        i += 1.0;
                    }
                    last = p;
                }
                Step::Cubic(c, d, p) => {
                    let (a, c, d, p) = (last, at(c), at(d), at(p));
                    let n = parts(0.75 * bend(a, c, d).max(bend(c, d, p)) / TOLERANCE);
                    let mut i = 1.0;
                    while i <= n {
                        let t = i / n;
                        let u = 1.0 - t;
                        let q = if i == n { p } else { [0, 1].map(|k| u * u * u * a[k] + 3.0 * u * u * t * c[k] + 3.0 * u * t * t * d[k] + t * t * t * p[k]) };
                        line(last, q)?;
                        last = q;
                        i += 1.0;
                    }
                    last = p;
                }
                Step::Close => {
                    line(last, first)?;
                    last = first;
                }
            }
        }
        line(last, first)
    }

    /// The contours of a TrueType outline.
    pub fn from_outline(outline: &Outline, path: &mut Path) {
        for contour in outline.contours() {
            Self::contour(contour.iter().map(|p| ([p.x, p.y], p.on_curve)), contour.len(), path);
        }
    }
    /// One contour of points that are on the curve or control it: between two of the latter one on the curve is meant.
    pub fn contour(points: impl Iterator<Item = ([f32; 2], bool)> + Clone, count: usize, path: &mut Path) {
        if count < 2 {
            return;
        }
        let middle = |a: [f32; 2], b: [f32; 2]| [(a[0] + b[0]) * 0.5, (a[1] + b[1]) * 0.5];
        let mut all = points.clone();
        let (Some(first), Some(last)) = (all.next(), points.clone().last()) else { return };
        // Where the contour begins, and what is left of it then.
        let (start, skip) = if first.1 { (first.0, 1) } else if last.1 { (last.0, 0) } else { (middle(last.0, first.0), 0) };
        path.steps.push(Step::Move(start));
        let mut control: Option<[f32; 2]> = None;
        for (p, on) in points.skip(skip) {
            match (control, on) {
                (None, true) => path.steps.push(Step::Line(p)),
                (None, false) => control = Some(p),
                (Some(c), true) => { path.steps.push(Step::Quad(c, p)); control = None; }
                (Some(c), false) => { path.steps.push(Step::Quad(c, middle(c, p))); control = Some(p); }
            }
        }
        if let Some(c) = control { path.steps.push(Step::Quad(c, start)); }
        path.steps.push(Step::Close);
    }
}

/// A font as far as drawing needs it: outlines by the number of a glyph.
pub trait Outlines {
    /// A number that no other font of this process has, nor this one with other settings.
    fn id(&self) -> u64;
    /// The units of its outlines in an em.
    fn em(&self) -> f32;
    /// Put the glyph's outline into `path`, with y up. An error is for one that is broken; a space has an empty one.
    fn outline(&self, glyph: u32, path: &mut Path) -> Result<(), FontError>;
    /// Whether `color` may have something for any glyph.
    fn has_colors(&self) -> bool {
        false
    }
    /// What the glyph has in place of its outline, when it has colors of its own. `pixels` is how large an em is drawn,
    /// and `ink` the color of the text, which a part of the glyph may have.
    fn color(&self, glyph: u32, pixels: f32, ink: crate::color::Color) -> Option<crate::color::Colored<'_>> {
        let _ = (glyph, pixels, ink);
        None
    }
}

/// The next number for `Outlines::id`.
pub fn next_id() -> u64 {
    use core::sync::atomic::{AtomicU64, Ordering::Relaxed};
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Relaxed)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn area(lines: &[LineSegment]) -> f32 {
        lines.iter().map(|l| (l.x0 + l.x1) * 0.5 * (l.y1 - l.y0)).sum::<f32>().abs()
    }
    const SAME: [f32; 6] = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0];

    #[test]
    fn a_curve_has_the_area_of_its_formula() {
        // Under a parabola lie two thirds of its box. A circle of four cubics is one to 3 in 10,000.
        let mut p = Path::new();
        p.move_to(0.0, 0.0).quad_to(50.0, 200.0, 100.0, 0.0);
        let mut lines = Vec::new();
        p.flatten(&SAME, &mut lines).unwrap();
        assert!((area(&lines) - 100.0 * 100.0 * 2.0 / 3.0).abs() < 8.0, "{}", area(&lines));
        let (r, k) = (100.0f32, 55.228_475f32);
        let mut c = Path::new();
        c.move_to(r, 0.0).cubic_to([r, k], [k, r], [0.0, r]).cubic_to([-k, r], [-r, k], [-r, 0.0])
            .cubic_to([-r, -k], [-k, -r], [0.0, -r]).cubic_to([k, -r], [r, -k], [r, 0.0]).close();
        lines.clear();
        c.flatten(&SAME, &mut lines).unwrap();
        assert!((area(&lines) / (r * r * core::f32::consts::PI) - 1.0).abs() < 1e-3);
    }

    #[test]
    fn a_contour_may_begin_anywhere() {
        // The same circle of eight points, begun at each of them.
        let points: Vec<([f32; 2], bool)> = [(1, 0, true), (1, 1, false), (0, 1, true), (-1, 1, false), (-1, 0, true), (-1, -1, false), (0, -1, true), (1, -1, false)]
            .iter().map(|&(x, y, on)| ([x as f32 * 64.0, y as f32 * 64.0], on)).collect();
        // And one of control points alone.
        let loose: Vec<_> = points.iter().filter(|p| !p.1).copied().collect();
        for all in [points, loose] {
            for start in 0..all.len() {
                let turned = all[start..].iter().chain(&all[..start]).copied();
                let mut path = Path::new();
                Path::contour(turned, all.len(), &mut path);
                let mut lines = Vec::new();
                path.flatten(&SAME, &mut lines).unwrap();
                let want = 4.0 * 64.0 * 64.0 * 5.0 / 6.0;
                assert!((area(&lines) / want - 1.0).abs() < 2e-3, "from {start}: {} and {want}", area(&lines));
            }
        }
    }
}
