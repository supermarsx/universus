//! Elementary functions with the same bits on every platform.
//!
//! `f32::sin` and friends call the C library of the operating system, whose
//! last digits differ. These versions use only IEEE additions,
//! multiplications and divisions, so a Windows and a Linux server draw the
//! same bytes. Image code must not use the standard ones; a test checks that.

use std::f64::consts::{FRAC_PI_2, LN_2};

pub(crate) trait Det: Copy {
    fn sin_cos_det(self) -> (Self, Self);
    fn exp_det(self) -> Self;
    fn ln_det(self) -> Self;
    fn pow_det(self, power: Self) -> Self;
    fn sin_det(self) -> Self;
    fn cos_det(self) -> Self;
    fn sq(self) -> Self;
}

impl Det for f32 {
    fn sin_cos_det(self) -> (f32, f32) {
        let quarter = (f64::from(self) / FRAC_PI_2).round();
        let x = f64::from(self) - quarter * FRAC_PI_2;
        let x2 = x * x;
        let sine = x
            * (1.0
                - x2 / 6.0
                    * (1.0
                        - x2 / 20.0 * (1.0 - x2 / 42.0 * (1.0 - x2 / 72.0 * (1.0 - x2 / 110.0)))));
        let cosine = 1.0
            - x2 / 2.0
                * (1.0 - x2 / 12.0 * (1.0 - x2 / 30.0 * (1.0 - x2 / 56.0 * (1.0 - x2 / 90.0))));
        let (s, c) = match (quarter as i64).rem_euclid(4) {
            0 => (sine, cosine),
            1 => (cosine, -sine),
            2 => (-sine, -cosine),
            _ => (-cosine, sine),
        };
        (s as f32, c as f32)
    }

    fn exp_det(self) -> f32 {
        exp64(f64::from(self)) as f32
    }

    fn ln_det(self) -> f32 {
        ln64(f64::from(self)) as f32
    }

    /// Zero and below give zero.
    fn pow_det(self, power: f32) -> f32 {
        if self <= 0.0 {
            return 0.0;
        }
        exp64(ln64(f64::from(self)) * f64::from(power)) as f32
    }

    fn sin_det(self) -> f32 {
        self.sin_cos_det().0
    }

    fn cos_det(self) -> f32 {
        self.sin_cos_det().1
    }

    #[inline(always)]
    fn sq(self) -> f32 {
        self * self
    }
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
    if x <= 0.0 {
        return -1.0e3;
    }
    let bits = x.to_bits();
    let mut exponent = (bits >> 52 & 0x7FF) as i64 - 1023;
    let mut mantissa = f64::from_bits((bits & 0x000F_FFFF_FFFF_FFFF) | (1023_u64 << 52));
    if mantissa > std::f64::consts::SQRT_2 {
        mantissa *= 0.5;
        exponent += 1;
    }
    let t = (mantissa - 1.0) / (mantissa + 1.0);
    let t2 = t * t;
    let series = 1.0
        + t2 * (1.0 / 3.0
            + t2 * (1.0 / 5.0
                + t2 * (1.0 / 7.0 + t2 * (1.0 / 9.0 + t2 * (1.0 / 11.0 + t2 / 13.0)))));
    exponent as f64 * LN_2 + 2.0 * t * series
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn close_to_the_standard_functions() {
        for step in -400..400 {
            let x = step as f32 * 0.0371;
            let (s, c) = x.sin_cos_det();
            assert!((s - x.sin()).abs() < 1e-6 && (c - x.cos()).abs() < 1e-6);
            assert!((x.exp_det() / x.exp() - 1.0).abs() < 1e-5);
            let y = x.abs() + 0.001;
            assert!((y.ln_det() - y.ln()).abs() < 1e-5);
            assert!((y.pow_det(0.7) / y.powf(0.7) - 1.0).abs() < 1e-5);
        }
    }

    /// Guards the promise at the top of this file.
    #[test]
    fn image_code_does_not_call_the_c_library() {
        fn scan(folder: &std::path::Path, found: &mut Vec<String>) {
            for entry in std::fs::read_dir(folder).expect("source folder") {
                let path = entry.expect("source entry").path();
                if path.is_dir() {
                    scan(&path, found);
                } else if path.file_name().is_some_and(|name| name != "det.rs") {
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
                    ] {
                        if text.contains(call) {
                            found.push(format!("{} uses {call}", path.display()));
                        }
                    }
                }
            }
        }
        let source = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut found = Vec::new();
        scan(&source.join("globe"), &mut found);
        scan(&source.join("vista"), &mut found);
        assert!(found.is_empty(), "{found:?}");
    }
}
