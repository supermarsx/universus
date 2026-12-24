//! Vectors, elementary functions and noise with the same bits on every platform.
//!
//! Only IEEE additions, multiplications, divisions and square roots are used:
//! the C library's sine or power differs between Windows and Linux.

use std::f64::consts::{FRAC_PI_2, LN_2};
use std::ops::{Add, Mul, Neg, Sub};

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct V3 {
    pub x: f32,
    pub y: f32,
    pub z: f32,
}

pub const fn v3(x: f32, y: f32, z: f32) -> V3 {
    V3 { x, y, z }
}

impl Add for V3 {
    type Output = V3;
    #[inline(always)]
    fn add(self, o: V3) -> V3 {
        v3(self.x + o.x, self.y + o.y, self.z + o.z)
    }
}
impl Sub for V3 {
    type Output = V3;
    #[inline(always)]
    fn sub(self, o: V3) -> V3 {
        v3(self.x - o.x, self.y - o.y, self.z - o.z)
    }
}
impl Mul<f32> for V3 {
    type Output = V3;
    #[inline(always)]
    fn mul(self, k: f32) -> V3 {
        v3(self.x * k, self.y * k, self.z * k)
    }
}
/// Component by component, for colours.
impl Mul for V3 {
    type Output = V3;
    #[inline(always)]
    fn mul(self, o: V3) -> V3 {
        v3(self.x * o.x, self.y * o.y, self.z * o.z)
    }
}
impl Neg for V3 {
    type Output = V3;
    #[inline(always)]
    fn neg(self) -> V3 {
        v3(-self.x, -self.y, -self.z)
    }
}

impl V3 {
    #[inline(always)]
    pub fn dot(self, o: V3) -> f32 {
        self.x * o.x + self.y * o.y + self.z * o.z
    }
    #[inline(always)]
    pub fn len(self) -> f32 {
        self.dot(self).sqrt()
    }
    #[inline(always)]
    pub fn unit(self) -> V3 {
        self * (1.0 / self.len().max(1e-12))
    }
    pub fn cross(self, o: V3) -> V3 {
        v3(
            self.y * o.z - self.z * o.y,
            self.z * o.x - self.x * o.z,
            self.x * o.y - self.y * o.x,
        )
    }
    #[inline(always)]
    pub fn abs(self) -> V3 {
        v3(self.x.abs(), self.y.abs(), self.z.abs())
    }
    #[inline(always)]
    pub fn max0(self) -> V3 {
        v3(self.x.max(0.0), self.y.max(0.0), self.z.max(0.0))
    }
    pub fn mix(self, o: V3, t: f32) -> V3 {
        self * (1.0 - t) + o * t
    }
    pub fn luma(self) -> f32 {
        0.2126 * self.x + 0.7152 * self.y + 0.0722 * self.z
    }
}

/// Rows of a rotation.
#[derive(Debug, Clone, Copy)]
pub struct M3(pub V3, pub V3, pub V3);

impl M3 {
    pub const ONE: M3 = M3(v3(1.0, 0.0, 0.0), v3(0.0, 1.0, 0.0), v3(0.0, 0.0, 1.0));

    #[inline(always)]
    pub fn apply(&self, p: V3) -> V3 {
        v3(self.0.dot(p), self.1.dot(p), self.2.dot(p))
    }
    pub fn turned(&self) -> M3 {
        M3(
            v3(self.0.x, self.1.x, self.2.x),
            v3(self.0.y, self.1.y, self.2.y),
            v3(self.0.z, self.1.z, self.2.z),
        )
    }
    pub fn then(&self, first: &M3) -> M3 {
        let columns = first.turned();
        M3(
            columns.apply(self.0),
            columns.apply(self.1),
            columns.apply(self.2),
        )
    }
    /// Turn by degrees about x, y or z (axis 0, 1, 2).
    pub fn about(axis: usize, degrees: f32) -> M3 {
        let (s, c) = sin_cos(degrees * (std::f32::consts::PI / 180.0));
        match axis {
            0 => M3(v3(1.0, 0.0, 0.0), v3(0.0, c, -s), v3(0.0, s, c)),
            1 => M3(v3(c, 0.0, s), v3(0.0, 1.0, 0.0), v3(-s, 0.0, c)),
            _ => M3(v3(c, -s, 0.0), v3(s, c, 0.0), v3(0.0, 0.0, 1.0)),
        }
    }
}

pub fn sin_cos(angle: f32) -> (f32, f32) {
    let quarter = (f64::from(angle) / FRAC_PI_2).round();
    let x = f64::from(angle) - quarter * FRAC_PI_2;
    let x2 = x * x;
    let sine = x * (1.0 - x2 / 6.0 * (1.0 - x2 / 20.0 * (1.0 - x2 / 42.0 * (1.0 - x2 / 72.0))));
    let cosine = 1.0
        - x2 / 2.0 * (1.0 - x2 / 12.0 * (1.0 - x2 / 30.0 * (1.0 - x2 / 56.0 * (1.0 - x2 / 90.0))));
    let (s, c) = match (quarter as i64).rem_euclid(4) {
        0 => (sine, cosine),
        1 => (cosine, -sine),
        2 => (-sine, -cosine),
        _ => (-cosine, sine),
    };
    (s as f32, c as f32)
}

/// Angle of a point, from -pi to pi.
pub fn angle_of(y: f32, x: f32) -> f32 {
    let (ax, ay) = (x.abs(), y.abs());
    let (low, high) = if ax > ay { (ay, ax) } else { (ax, ay) };
    if high <= 0.0 {
        return 0.0;
    }
    let t = low / high;
    // Halved once, then a series that is short because the argument is small.
    let h = t / (1.0 + (1.0 + t * t).sqrt());
    let h2 = h * h;
    let mut a = 2.0
        * h
        * (1.0
            - h2 * (1.0 / 3.0
                - h2 * (1.0 / 5.0 - h2 * (1.0 / 7.0 - h2 * (1.0 / 9.0 - h2 / 11.0)))));
    if ay > ax {
        a = std::f32::consts::FRAC_PI_2 - a;
    }
    if x < 0.0 {
        a = std::f32::consts::PI - a;
    }
    if y < 0.0 {
        -a
    } else {
        a
    }
}

pub fn exp(x: f32) -> f32 {
    exp64(f64::from(x)) as f32
}

/// Of numbers above zero.
pub fn ln(x: f32) -> f32 {
    ln64(f64::from(x)) as f32
}

/// Zero and below give zero.
pub fn pow(base: f32, power: f32) -> f32 {
    if base <= 0.0 {
        return 0.0;
    }
    exp64(ln64(f64::from(base)) * f64::from(power)) as f32
}

fn exp64(x: f64) -> f64 {
    let x = x.clamp(-600.0, 600.0);
    let whole = (x / LN_2).round();
    let r = x - whole * LN_2;
    let series = 1.0
        + r * (1.0
            + r / 2.0
                * (1.0
                    + r / 3.0
                        * (1.0 + r / 4.0 * (1.0 + r / 5.0 * (1.0 + r / 6.0 * (1.0 + r / 7.0))))));
    f64::from_bits(((whole as i64 + 1023) as u64) << 52) * series
}

fn ln64(x: f64) -> f64 {
    let bits = x.to_bits();
    let mut exponent = (bits >> 52 & 0x7FF) as i64 - 1023;
    let mut mantissa = f64::from_bits((bits & 0x000F_FFFF_FFFF_FFFF) | (1023_u64 << 52));
    if mantissa > std::f64::consts::SQRT_2 {
        mantissa *= 0.5;
        exponent += 1;
    }
    let t = (mantissa - 1.0) / (mantissa + 1.0);
    let t2 = t * t;
    let series =
        1.0 + t2 * (1.0 / 3.0 + t2 * (1.0 / 5.0 + t2 * (1.0 / 7.0 + t2 * (1.0 / 9.0 + t2 / 11.0))));
    exponent as f64 * LN_2 + 2.0 * t * series
}

#[inline(always)]
pub fn mix(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

#[inline(always)]
pub fn step(low: f32, high: f32, x: f32) -> f32 {
    let t = ((x - low) / (high - low)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// From 0 up to but not including 1.
#[inline(always)]
pub fn hash(x: i32, y: i32, z: i32) -> f32 {
    let mut h = (x as u32).wrapping_mul(0x9E37_79B1)
        ^ (y as u32).wrapping_mul(0x85EB_CA77)
        ^ (z as u32).wrapping_mul(0xC2B2_AE3D);
    h = (h ^ (h >> 15)).wrapping_mul(0x2C1B_3C6D);
    h = (h ^ (h >> 12)).wrapping_mul(0x297A_2D39);
    ((h ^ (h >> 15)) >> 8) as f32 / 16_777_216.0
}

/// Smooth noise from 0 to 1.
pub fn noise(p: V3) -> f32 {
    let (fx, fy, fz) = (p.x.floor(), p.y.floor(), p.z.floor());
    let (x, y, z) = (fx as i32, fy as i32, fz as i32);
    let ease = |t: f32| t * t * (3.0 - 2.0 * t);
    let (u, v, w) = (ease(p.x - fx), ease(p.y - fy), ease(p.z - fz));
    let along = |y, z| mix(hash(x, y, z), hash(x + 1, y, z), u);
    mix(
        mix(along(y, z), along(y + 1, z), v),
        mix(along(y, z + 1), along(y + 1, z + 1), v),
        w,
    )
}

/// Several octaves, from 0 to 1.
pub fn fbm(mut p: V3, octaves: u32) -> f32 {
    let (mut sum, mut weight, mut total) = (0.0, 0.5, 0.0);
    // Turned away from the axes, along which the grid would show.
    p = v3(
        0.36 * p.x + 0.48 * p.y - 0.80 * p.z,
        -0.80 * p.x + 0.60 * p.y,
        0.48 * p.x + 0.64 * p.y + 0.60 * p.z,
    );
    for _ in 0..octaves {
        sum += weight * noise(p);
        total += weight;
        weight *= 0.5;
        // Turned a little, so that the grids of the octaves do not coincide.
        p = v3(
            1.62 * p.x + 1.17 * p.z,
            2.03 * p.y + 5.3,
            1.62 * p.z - 1.17 * p.x,
        );
    }
    sum / total
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn close_to_the_standard_functions() {
        for i in -400..400 {
            let x = i as f32 * 0.0371;
            let (s, c) = sin_cos(x);
            assert!((s - x.sin()).abs() < 2e-6 && (c - x.cos()).abs() < 2e-6);
            assert!((exp(x) / x.exp() - 1.0).abs() < 1e-5);
            let y = x.abs() + 0.001;
            assert!((pow(y, 0.7) / y.powf(0.7) - 1.0).abs() < 1e-5);
            assert!((angle_of(s, c) - s.atan2(c)).abs() < 1e-5);
        }
    }

    /// Guards the promise at the top of this file.
    #[test]
    fn no_file_calls_the_c_library() {
        fn scan(folder: &std::path::Path, found: &mut Vec<String>) {
            for entry in std::fs::read_dir(folder).expect("source folder") {
                let path = entry.expect("source entry").path();
                if path.is_dir() {
                    scan(&path, found);
                } else if path.file_name().is_some_and(|name| name != "math.rs") {
                    let text = std::fs::read_to_string(&path).expect("source file");
                    for call in [
                        ".sin()",
                        ".cos()",
                        ".tan()",
                        ".sin_cos()",
                        ".exp()",
                        ".ln()",
                        ".powf(",
                        ".powi(",
                        ".asin()",
                        ".acos()",
                        ".atan2(",
                        ".exp2()",
                        ".log2()",
                        ".tanh()",
                        ".hypot(",
                        ".cbrt()",
                        ".mul_add(",
                    ] {
                        if text.contains(call) {
                            found.push(format!("{} uses {call}", path.display()));
                        }
                    }
                }
            }
        }
        let mut found = Vec::new();
        scan(
            &std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src"),
            &mut found,
        );
        assert!(found.is_empty(), "{found:?}");
    }
}
