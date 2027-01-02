//! A matrix that moves, turns, scales, and slants what is drawn, with the few functions that it and the paints need.

/// By `[a, b, c, d, e, f]` a point `(x, y)` goes to `(a x + c y + e, b x + d y + f)`, as in CSS. y goes down.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Matrix(pub [f64; 6]);

impl Default for Matrix {
    fn default() -> Self {
        Self::IDENTITY
    }
}
impl Matrix {
    pub const IDENTITY: Self = Self([1.0, 0.0, 0.0, 1.0, 0.0, 0.0]);
    pub const fn translate(x: f64, y: f64) -> Self {
        Self([1.0, 0.0, 0.0, 1.0, x, y])
    }
    pub const fn scale(x: f64, y: f64) -> Self {
        Self([x, 0.0, 0.0, y, 0.0, 0.0])
    }
    /// Clockwise, in turns: 0.25 is a right angle.
    pub fn rotate(turns: f64) -> Self {
        let (sin, cos) = sin_cos(turns);
        Self([cos, sin, -sin, cos, 0.0, 0.0])
    }
    /// What `inner` does, and then this.
    pub fn with(&self, inner: &Self) -> Self {
        let ([a, b, c, d, e, f], m) = (self.0, inner.0);
        Self([a * m[0] + c * m[1], b * m[0] + d * m[1], a * m[2] + c * m[3], b * m[2] + d * m[3], a * m[4] + c * m[5] + e, b * m[4] + d * m[5] + f])
    }
    pub fn apply(&self, x: f64, y: f64) -> [f64; 2] {
        let [a, b, c, d, e, f] = self.0;
        [a * x + c * y + e, b * x + d * y + f]
    }
    /// The way back, or None where everything falls on one line.
    pub fn inverse(&self) -> Option<Self> {
        let [a, b, c, d, e, f] = self.0;
        let det = a * d - b * c;
        if !(det.abs() > 1e-9) || !self.0.iter().all(|v| v.abs() < 1e9) {
            return None;
        }
        Some(Self([d / det, -b / det, -c / det, a / det, (c * f - d * e) / det, (b * e - a * f) / det]))
    }
    /// The numbers row by row, as a command has them.
    pub(crate) fn rows(&self) -> [f64; 6] {
        let [a, b, c, d, e, f] = self.0;
        [a, c, e, b, d, f]
    }
    /// Whether level lines stay level and upright ones upright.
    pub fn is_level(&self) -> bool {
        self.0[1] == 0.0 && self.0[2] == 0.0
    }
    /// The whole pixels that it moves by, where it does nothing else.
    pub fn whole_move(&self) -> Option<[i64; 2]> {
        let [a, b, c, d, e, f] = self.0;
        let whole = |v: f64| v == floor(v) && v.abs() < 1e9;
        ([a, b, c, d] == [1.0, 0.0, 0.0, 1.0] && whole(e) && whole(f)).then_some([e as i64, f as i64])
    }
}

pub(crate) fn floor(x: f64) -> f64 {
    if !(x.abs() < 4e18) { return x; }
    let whole = x as i64 as f64;
    if whole > x { whole - 1.0 } else { whole }
}
pub(crate) fn ceil(x: f64) -> f64 {
    -floor(-x)
}
/// By Newton's method from a half of the exponent.
pub(crate) fn sqrt(x: f64) -> f64 {
    if !(x > 0.0) { return 0.0; }
    let mut y = f64::from_bits((x.to_bits() >> 1) + (1023 << 51));
    for _ in 0..6 { y = 0.5 * (y + x / y); }
    y
}
/// By its series, after the number is halved until it is small.
pub(crate) fn exp(x: f64) -> f64 {
    let (mut x, mut halved) = (x.clamp(-700.0, 700.0), 0);
    while x.abs() > 0.125 { x /= 2.0; halved += 1; }
    let (mut sum, mut term) = (1.0, 1.0);
    for i in 1..10 { term *= x / f64::from(i); sum += term; }
    for _ in 0..halved { sum *= sum; }
    sum
}
/// The sine and the cosine of an angle in turns, by their series. Right angles are exact.
pub(crate) fn sin_cos(turns: f64) -> (f64, f64) {
    let turns = turns - floor(turns);
    let quarter = floor(turns * 4.0 + 0.5);
    let x = (turns - quarter / 4.0) * core::f64::consts::TAU;
    let (mut sin, mut cos, mut term) = (0.0, 0.0, 1.0);
    for i in 0..20u32 {
        match i % 4 { 0 => cos += term, 1 => sin += term, 2 => cos -= term, _ => sin -= term }
        term *= x / f64::from(i + 1);
    }
    match quarter as u32 % 4 { 0 => (sin, cos), 1 => (cos, -sin), 2 => (-sin, -cos), _ => (-cos, sin) }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn the_functions_are_those_of_the_books() {
        extern crate std;
        for i in -400..400 {
            let x = f64::from(i) / 37.0;
            let (sin, cos) = sin_cos(x);
            let (s, c) = (x * core::f64::consts::TAU).sin_cos();
            assert!((sin - s).abs() < 1e-9 && (cos - c).abs() < 1e-9);
            assert!((exp(x) / x.exp() - 1.0).abs() < 1e-9 && (sqrt(x.abs()) - x.abs().sqrt()).abs() < 1e-12);
            assert!(floor(x) == x.floor() && ceil(x) == x.ceil());
        }
        let m = Matrix::translate(7.0, 9.0).with(&Matrix::rotate(0.1)).with(&Matrix::scale(2.0, 3.0));
        let [x, y] = m.inverse().unwrap().with(&m).apply(5.0, 6.0);
        assert!((x - 5.0).abs() < 1e-9 && (y - 6.0).abs() < 1e-9);
        assert_eq!(Matrix::rotate(0.25).apply(1.0, 0.0), [0.0, 1.0]);
    }
}
