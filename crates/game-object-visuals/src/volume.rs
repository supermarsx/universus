//! Smoke, dust and steam: places where the air itself catches the light.

use crate::math::{fbm, ln, step, v3, V3};

/// A puff within an ellipsoid, thin and torn at its edge.
#[derive(Debug, Clone, Copy)]
pub struct Cloud {
    pub middle: V3,
    pub half: V3,
    /// Share of the light that goes on after it met a particle.
    pub colour: V3,
    /// Light meets a particle about this often on the way of one unit.
    pub thick: f32,
    pub seed: f32,
    /// Light of its own, as in fire.
    pub glow: V3,
}

impl Cloud {
    pub fn density(&self, p: V3) -> f32 {
        let q = p - self.middle;
        let inside = v3(q.x / self.half.x, q.y / self.half.y, q.z / self.half.z);
        let far = inside.len();
        if far >= 1.0 {
            return 0.0;
        }
        let scale = 2.1 / self.half.x.max(self.half.y).max(self.half.z);
        let lie = q * scale + v3(self.seed * 3.1, self.seed * 1.7, self.seed);
        // Whirls bend the finer structure.
        let bend = fbm(lie * 0.8 + v3(5.0, 2.0, 9.0), 3) - 0.5;
        let torn = fbm(lie * 1.5 + v3(bend, bend * 0.6, -bend) * 2.4, 5);
        let edge = 1.0 - far;
        self.thick * step(0.30, 0.72, torn * 0.62 + edge * 0.62 - 0.08) * step(0.0, 0.18, edge)
    }

    /// Where a ray goes in and out of the ellipsoid.
    pub fn crossing(&self, from: V3, ray: V3) -> Option<(f32, f32)> {
        let shrink = |v: V3| v3(v.x / self.half.x, v.y / self.half.y, v.z / self.half.z);
        let (o, d) = (shrink(from - self.middle), shrink(ray));
        let (a, b, c) = (d.dot(d), o.dot(d), o.dot(o) - 1.0);
        let h = b * b - a * c;
        if h <= 0.0 {
            return None;
        }
        let h = h.sqrt();
        let (near, far) = ((-b - h) / a, (-b + h) / a);
        (far > 0.0).then_some((near.max(0.0), far))
    }

    /// Where light first meets a particle before `end`. On the mean of many
    /// tries this is exact, whatever the density does on the way.
    pub fn first(
        &self,
        from: V3,
        ray: V3,
        end: f32,
        mut chance: impl FnMut() -> f32,
    ) -> Option<f32> {
        let (near, far) = self.crossing(from, ray)?;
        let far = far.min(end);
        let mut t = near;
        for _ in 0..64 {
            t -= ln((1.0 - chance()).max(1e-6)) / self.thick;
            if t >= far {
                return None;
            }
            if chance() * self.thick < self.density(from + ray * t) {
                return Some(t);
            }
        }
        None
    }

    /// How often light would meet a particle on this way, by a few looks.
    pub fn along(&self, from: V3, ray: V3, end: f32, shift: f32) -> f32 {
        const LOOKS: usize = 5;
        let Some((near, far)) = self.crossing(from, ray) else {
            return 0.0;
        };
        let long = far.min(end) - near;
        if long <= 0.0 {
            return 0.0;
        }
        let part = long / LOOKS as f32;
        (0..LOOKS)
            .map(|k| self.density(from + ray * (near + part * (k as f32 + shift))))
            .sum::<f32>()
            * part
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::math::{exp, hash};

    fn puff() -> Cloud {
        Cloud {
            middle: v3(0.0, 0.0, 0.0),
            half: v3(0.5, 0.3, 0.4),
            colour: v3(0.5, 0.5, 0.5),
            thick: 6.0,
            seed: 2.0,
            glow: V3::default(),
        }
    }

    #[test]
    fn a_ray_beside_it_meets_nothing() {
        let away = v3(-2.0, 0.31, 0.0);
        assert!(puff().crossing(away, v3(1.0, 0.0, 0.0)).is_none());
        assert_eq!(puff().density(v3(0.51, 0.0, 0.0)), 0.0);
    }

    /// Chance and sum have to agree on how much light comes through.
    #[test]
    fn what_comes_through_follows_the_density() {
        let (from, ray) = (v3(-2.0, 0.02, 0.05), v3(1.0, 0.0, 0.0));
        let tries = 6000;
        let through = (0..tries)
            .filter(|index| {
                let mut k = 0;
                puff()
                    .first(from, ray, 9.0, || {
                        k += 1;
                        hash(*index, k, 5)
                    })
                    .is_none()
            })
            .count() as f32
            / tries as f32;
        let fine: f32 = (0..2000)
            .map(|k| puff().density(from + ray * (1.5 + k as f32 / 2000.0)) / 2000.0)
            .sum();
        assert!((through - exp(-fine)).abs() < 0.03, "{through} {fine}");
    }
}
