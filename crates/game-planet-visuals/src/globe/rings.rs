//! Planetary rings: thousands of ringlets, gaps, and shadows both ways.

use super::noise::{fbm, noise, Lod};
use super::{Rolls, SUN};
use crate::math::{clamp01, smoothstep, Vec3};
use crate::PlanetVisualProfile;

pub(crate) struct Rings {
    seed: u32,
    inner: f32,
    outer: f32,
    /// Places and half widths of the clear gaps.
    gaps: Vec<(f32, f32)>,
    density: f32,
    warm: Vec3,
    pale: Vec3,
}

/// Rings with their axis fixed in view space.
pub(crate) struct PlacedRings<'a> {
    rings: &'a Rings,
    axis: Vec3,
}

pub(crate) struct RingSample {
    pub(crate) colour: Vec3,
    pub(crate) opacity: f32,
    pub(crate) in_front: bool,
}

impl Rings {
    pub(crate) fn new(profile: &PlanetVisualProfile) -> Self {
        let mut rolls = Rolls::new(profile.seed, 0x2146);
        let key = profile.archetype_key.as_str();
        let grand = key.contains("saturn");
        let tints = [
            // Dusty ice, clean ice, rock and rust, dark carbon.
            (0xA98C68, 0xE6D8BC),
            (0x98A2AE, 0xE4ECF2),
            (0x8E6650, 0xD2B494),
            (0x6E6A68, 0xB4B0AA),
        ];
        let choice = if grand {
            0
        } else if profile.temperature_c < -60 {
            [0, 1, 1, 3][rolls.pick(4)]
        } else {
            rolls.pick(tints.len())
        };
        let inner = rolls.range(1.20, 1.36);
        let outer = if grand {
            rolls.range(1.74, 1.80)
        } else {
            rolls.range(1.52, 1.78)
        };
        let count = 1 + rolls.pick(3);
        let mut gaps = Vec::new();
        for index in 0..count {
            let place = inner + (outer - inner) * rolls.range(0.25, 0.9);
            let width = if index == 0 {
                rolls.range(0.010, 0.020)
            } else {
                rolls.range(0.003, 0.008)
            };
            gaps.push((place, width));
        }
        Self {
            seed: profile.seed as u32 ^ 0x4149,
            inner,
            outer,
            gaps,
            density: if grand { 1.0 } else { rolls.range(0.55, 1.0) },
            warm: super::families::hex(tints[choice].0),
            pale: super::families::hex(tints[choice].1),
        }
    }

    pub(crate) fn tint(&self, share: f32) -> Vec3 {
        self.warm.lerp(self.pale, share)
    }

    pub(crate) fn placed(&self, axis: Vec3) -> PlacedRings<'_> {
        PlacedRings { rings: self, axis }
    }

    /// Opacity seen from straight above and the mix of the two tints.
    pub(crate) fn matter(&self, r: f32, lod: Lod) -> (f32, f32) {
        // Two samples wide, so the edges never alias.
        let soft = 0.9 / lod.max_frequency;
        let inside = smoothstep(self.inner - soft, self.inner + 0.02 + soft, r)
            * smoothstep(self.outer + soft, self.outer - 0.008 - soft, r);
        if inside <= 0.0 {
            return (0.0, 0.0);
        }
        let along = Vec3::new(r, 0.37, 0.61);
        let broad = fbm(along, 5.0, 3, 0.6, self.seed, lod);
        let fine = fbm(along, 38.0, 5, 0.75, self.seed ^ 0x9, lod);
        let place = (r - self.inner) / (self.outer - self.inner);
        // A thin inner veil, a dense middle and a lighter outer band.
        let body =
            0.25 + 0.75 * smoothstep(0.05, 0.34, place) - 0.25 * smoothstep(0.62, 0.72, place);
        let mut opacity = (body + broad * 0.42 + fine * 0.34) * inside;
        for (centre, half) in &self.gaps {
            let depth = clamp01(half / soft);
            let wide = half.max(soft);
            let near = 1.0 - smoothstep(wide * 0.7, wide * 1.4, (r - centre).abs());
            opacity *= 1.0 - near * depth * 0.95;
        }
        let tint = clamp01(0.5 + broad * 0.6 + noise(along * 31.0, self.seed ^ 0x5) * 0.3);
        (clamp01(opacity) * self.density, tint)
    }
}

impl PlacedRings<'_> {
    pub(crate) fn sample(&self, x: f32, y: f32, sun: Vec3, lod: Lod) -> Option<RingSample> {
        let axis = self.axis;
        let tilt = axis.z.abs().max(0.05);
        let z = -(axis.x * x + axis.y * y) / if axis.z < 0.0 { -tilt } else { tilt };
        let r2 = x * x + y * y + z * z;
        let rings = self.rings;
        if r2 < (rings.inner - 0.05) * (rings.inner - 0.05)
            || r2 > (rings.outer + 0.05) * (rings.outer + 0.05)
        {
            return None;
        }
        // Foreshortening packs the ringlets closer along the short axis.
        let across = (x * axis.x + y * axis.y).abs() / r2.sqrt();
        let squeeze = 1.0 + across * (1.0 / tilt - 1.0);
        let lod = Lod {
            max_frequency: lod.max_frequency / squeeze.max(1.0),
        };
        let (matter, tint) = rings.matter(r2.sqrt(), lod);
        if matter <= 0.002 {
            return None;
        }
        // A slanted look through the sheet meets more of it.
        let opacity = 1.0 - (1.0 - matter * 0.97) * (1.0 - matter * 0.35);
        let place = Vec3::new(x, y, z);
        let towards = place.dot(sun);
        let shadow = if towards < 0.0 {
            smoothstep(0.985, 1.02, (place - sun * towards).length())
        } else {
            1.0
        };
        let height = axis.dot(sun);
        let lit_side = height * axis.z > 0.0;
        // Ice scatters light through the sheet, so the far side is not black.
        let slant = 0.55 + 0.45 * height.abs().sqrt();
        let through = if lit_side { 1.0 } else { 0.55 - 0.25 * matter };
        let colour = rings.tint(tint);
        let light = SUN * 0.46 * slant * through * shadow + 0.012;
        Some(RingSample {
            colour: colour * light,
            opacity,
            in_front: z > 0.0,
        })
    }

    /// Share of the sun that reaches the planet through the rings.
    pub(crate) fn light_through(&self, n: Vec3, sun: Vec3, lod: Lod) -> f32 {
        let height = self.axis.dot(sun);
        if height.abs() < 0.02 {
            return 1.0;
        }
        let distance = -n.dot(self.axis) / height;
        if distance <= 0.0 {
            return 1.0;
        }
        let r = (n + sun * distance).length();
        if r > self.rings.outer + 0.05 || r < self.rings.inner - 0.05 {
            return 1.0;
        }
        let lod = Lod {
            max_frequency: lod.max_frequency * 0.35,
        };
        1.0 - self.rings.matter(r, lod).0 * 0.80
    }
}
