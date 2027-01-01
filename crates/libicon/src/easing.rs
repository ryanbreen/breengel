//! Curves for movement: each takes the part of the time that has passed, 0 to 1, and gives the part of
//! the way that is done. Some go past the end and come back.
//!
//! They are written from what each describes (a power, a dropped ball, a spring), and need no library
//! of mathematics.

/// The same speed all the way.
pub fn linear(t: f32) -> f32 {
    t
}

/// What is left shrinks with the third power: a fast start and a soft stop.
pub fn ease_out_cubic(t: f32) -> f32 {
    let left = 1.0 - t;
    1.0 - left * left * left
}

/// The third power: a slow start.
pub fn ease_in_cubic(t: f32) -> f32 {
    t * t * t
}

/// Each half of the way at twice the speed: a slow start and a soft stop.
pub fn ease_in_out_cubic(t: f32) -> f32 {
    if t < 0.5 {
        return 4.0 * t * t * t;
    }
    let left = -2.0 * t + 2.0;
    1.0 - left * left * left / 2.0
}

/// A spring let go: a wave around the end that halves with each tenth of the time. Three tenths are
/// one wave, and it begins a quarter of a wave before its first crossing, at the far side.
pub fn ease_out_elastic(t: f32) -> f32 {
    if t <= 0.0 {
        return 0.0;
    }
    if t >= 1.0 {
        return 1.0;
    }
    let tenth = 2.0 * core::f32::consts::PI / 3.0;
    let height = power_of_two(-10.0 * t);
    let wave = sin_approx((t * 10.0 - 0.75) * tenth);
    height * wave + 1.0
}

/// A ball that falls to the end and comes up three times, each time a quarter as high, and so for half
/// as long. In units of the first fall the times are 1, 1, 1/2, and 1/4, together 2.75, and the fall is
/// a parabola that reaches 1 after the first.
pub fn ease_out_bounce(t: f32) -> f32 {
    const FALLS: f32 = 2.75;
    const GRAVITY: f32 = FALLS * FALLS;
    // Each parabola's end, its middle, and how far above the floor its top stays away from 1.
    for (end, middle, low) in [(1.0, 0.0, 0.0), (2.0, 1.5, 0.75), (2.5, 2.25, 0.9375)] {
        if t < end / FALLS {
            let t = t - middle / FALLS;
            return GRAVITY * t * t + low;
        }
    }
    let t = t - 2.625 / FALLS;
    GRAVITY * t * t + 0.984375
}

/// A cubic that goes a tenth past the end and comes back. With s for the weight of its square term,
/// the top is 4s^3 / 27(s+1)^2 past the end, which is a tenth for this s.
pub fn ease_out_back(t: f32) -> f32 {
    const S: f32 = 1.70158;
    let left = t - 1.0;
    1.0 + (S + 1.0) * left * left * left + S * left * left
}

/// The value a part `t` of the way from `a` to `b`.
#[inline]
pub fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

/// The same between whole numbers, toward zero.
#[inline]
pub fn lerp_i32(a: i32, b: i32, t: f32) -> i32 {
    (a as f32 + (b - a) as f32 * t) as i32
}

/// The sine, within a thousandth: a parabola through its zeros and its top, moved a little toward that
/// parabola's square, which makes up for most of the difference.
pub fn sin_approx(x: f32) -> f32 {
    use core::f32::consts::{PI, TAU};
    let mut x = x % TAU;
    if x > PI {
        x -= TAU;
    } else if x < -PI {
        x += TAU;
    }
    let parabola = x * (4.0 / PI - 4.0 / (PI * PI) * x.abs());
    0.225 * (parabola * parabola.abs() - parabola) + parabola
}

/// The cosine: the sine a quarter of a turn later.
pub fn cos_approx(x: f32) -> f32 {
    sin_approx(x + core::f32::consts::PI / 2.0)
}

/// 2 to the power of `x`: the whole part is the exponent of a number, and the rest is e to the power of
/// a small one, by the first six terms of its series.
fn power_of_two(x: f32) -> f32 {
    let x = x.clamp(-126.0, 126.0);
    let whole = x as i32;
    let y = (x - whole as f32) * core::f32::consts::LN_2;
    let rest = 1.0 + y * (1.0 + y * (0.5 + y * (1.0 / 6.0 + y * (1.0 / 24.0 + y / 120.0))));
    rest * f32::from_bits(((whole + 127) as u32) << 23)
}
