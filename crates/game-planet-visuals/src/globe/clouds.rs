//! Weather systems: latitude belts, spiral storms, fronts and fine texture.

use super::det::Det;
use super::noise::{fbm, ridged, warp, Lod};
use super::Rolls;
use crate::math::{clamp01, smoothstep, Vec3};

/// How a family's sky looks. Density comes from [`CloudField::density`].
#[derive(Debug, Clone, Copy)]
pub(crate) struct CloudStyle {
    /// Share of the globe under cloud, `0..1`.
    pub(crate) coverage: f32,
    /// Opacity of the thickest cloud, `0..1`.
    pub(crate) opacity: f32,
    pub(crate) colour: Vec3,
    /// Number of spiral storms.
    pub(crate) storms: u32,
    /// Largest storm radius, in planet radii.
    pub(crate) storm_size: f32,
    /// Stretch along the wind: 1 is round, 3 is streaky.
    pub(crate) streak: f32,
    /// Base size of the systems, in cycles per radius.
    pub(crate) frequency: f32,
}

impl CloudStyle {
    pub(crate) const NONE: Self = Self {
        coverage: 0.0,
        opacity: 0.0,
        colour: Vec3::ZERO,
        storms: 0,
        storm_size: 0.0,
        streak: 1.0,
        frequency: 2.0,
    };
}

#[derive(Debug, Clone, Copy)]
struct Storm {
    centre: Vec3,
    radius: f32,
    twist: f32,
}

pub(crate) struct CloudField {
    pub(crate) style: CloudStyle,
    storms: Vec<Storm>,
    seed: u32,
    offset: Vec3,
    spin: (f32, f32),
}

impl CloudField {
    pub(crate) fn new(style: CloudStyle, seed: u64, time_days: f32) -> Self {
        let mut rolls = Rolls::new(seed, 0xC10D);
        let wanted = if style.storms == 0 {
            0
        } else {
            1 + rolls.pick(style.storms as usize)
        };
        let mut storms: Vec<Storm> = Vec::with_capacity(wanted);
        // A few spare tries, since storms that would touch are dropped.
        for attempt in 0..wanted * 3 {
            if storms.len() == wanted {
                break;
            }
            let north = if attempt % 2 == 0 { 1.0 } else { -1.0 };
            let y = north * rolls.range(0.16, 0.78);
            let turn = rolls.range(0.0, std::f32::consts::TAU);
            let ring = (1.0 - y * y).sqrt();
            let storm = Storm {
                centre: Vec3::new(ring * turn.cos_det(), y, ring * turn.sin_det()),
                radius: style.storm_size * (0.30 + 0.70 * rolls.range(0.0, 1.0).sq()),
                twist: -north * rolls.range(2.6, 4.6),
            };
            let apart = storms.iter().all(|other| {
                (other.centre - storm.centre).length() > (other.radius + storm.radius) * 1.5
            });
            if apart {
                storms.push(storm);
            }
        }
        let offset = rolls.offset();
        // Weather drifts slowly around the axis with the snapshot time.
        let spin = (time_days * 0.021 % std::f32::consts::TAU).sin_cos_det();
        Self {
            style,
            storms,
            seed: seed as u32 ^ 0x00C1_0D5E,
            offset,
            spin,
        }
    }

    /// Cloud thickness at a point of the unit sphere, `0..1`.
    pub(crate) fn density(&self, p: Vec3, lod: Lod) -> f32 {
        if self.style.coverage <= 0.01 {
            return 0.0;
        }
        let p = Vec3::new(
            p.x * self.spin.1 + p.z * self.spin.0,
            p.y,
            p.z * self.spin.1 - p.x * self.spin.0,
        );
        let mut q = p;
        let mut storm_lift = 0.0_f32;
        let mut eye = 1.0_f32;
        for storm in &self.storms {
            let distance = (p - storm.centre).length() / storm.radius;
            if distance > 2.4 {
                continue;
            }
            let fall = 1.0 / (1.0 + 2.2 * distance + 3.0 * distance * distance)
                * smoothstep(2.4, 1.2, distance);
            q = rotate(q, storm.centre, storm.twist * fall);
            storm_lift += smoothstep(1.35, 0.12, distance) * 0.42;
            eye *= smoothstep(0.015, 0.10, distance + 0.02);
        }

        let latitude = p.y;
        let f = self.style.frequency;
        let anchored = q + self.offset;
        let stretched = Vec3::new(anchored.x, anchored.y * self.style.streak, anchored.z);
        let bend = warp(stretched, f * 0.9, 3, self.seed ^ 0x11, lod);
        let bent = stretched + bend * (0.34 / f);

        // Large systems decide where cloud can be; the rest shapes it.
        let systems = fbm(bent, f, 3, 0.52, self.seed, lod);
        let fronts = ridged(bent, f * 1.7, 4, 0.55, self.seed ^ 0x22, lod);
        let texture = fbm(bent + bend * 0.05, f * 4.6, 7, 0.60, self.seed ^ 0x33, lod);
        let cells = 1.0 - fbm(bent, f * 13.0, 4, 0.55, self.seed ^ 0x44, lod).abs() * 1.7;

        // Wet equator, dry horse latitudes, stormy middle latitudes.
        let a = latitude.abs();
        let belts = 0.15 * (-(a * a) / 0.018).exp_det() - 0.16 * bump(a, 0.40, 0.15)
            + 0.15 * bump(a, 0.74, 0.17);

        let field = systems * 0.46
            + (fronts - 0.42) * 0.36
            + texture * 0.25
            + (cells - 0.5) * 0.10
            + belts
            + storm_lift;
        let threshold = 0.52 - self.style.coverage * 0.86;
        let body = smoothstep(threshold, threshold + 0.72, field);
        let veil = smoothstep(threshold - 0.22, threshold + 0.40, field + texture * 0.12) * 0.16;
        let lit = clamp01(body * (0.80 + 0.32 * texture) + veil);
        lit * eye
    }
}

fn bump(x: f32, centre: f32, width: f32) -> f32 {
    let d = (x - centre) / width;
    (-d * d).exp_det()
}

/// Rotation of `p` about a unit `axis`.
fn rotate(p: Vec3, axis: Vec3, angle: f32) -> Vec3 {
    let (s, c) = angle.sin_cos_det();
    p * c + axis.cross(p) * s + axis * (axis.dot(p) * (1.0 - c))
}
