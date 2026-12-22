//! Single scattering in a thin exponential shell, with a cheap estimate of the
//! light scattered more than once.
//!
//! Distances are in planet radii. The shell is a few times thicker than a real
//! one, so that it is still visible on a small globe.

use super::det::Det;
use super::noise::exp_fast;
use crate::math::{clamp01, Vec3};

#[derive(Debug, Clone, Copy)]
pub(crate) struct AtmosphereModel {
    /// Molecular scattering per radius at the ground.
    pub(crate) rayleigh: Vec3,
    /// Haze scattering per radius at the ground.
    pub(crate) mie: Vec3,
    /// Haze absorption per radius at the ground.
    pub(crate) mie_absorption: Vec3,
    pub(crate) scale_height: f32,
    pub(crate) haze_height: f32,
    /// Forward preference of the haze.
    pub(crate) anisotropy: f32,
}

impl AtmosphereModel {
    pub(crate) const NONE: Self = Self {
        rayleigh: Vec3::ZERO,
        mie: Vec3::ZERO,
        mie_absorption: Vec3::ZERO,
        scale_height: 0.012,
        haze_height: 0.006,
        anisotropy: 0.7,
    };

    pub(crate) fn is_visible(&self) -> bool {
        self.rayleigh.z + self.rayleigh.x + self.mie.x + self.mie.z > 1e-4
    }

    pub(crate) fn top(&self) -> f32 {
        if self.is_visible() {
            1.0 + self.scale_height.max(self.haze_height) * 7.0
        } else {
            1.0
        }
    }
}

const HEIGHTS: usize = 48;
const ANGLES: usize = 256;
const VIEW_STEPS: usize = 16;

/// Precomputed optical depth towards the sun.
pub(crate) struct Atmosphere {
    pub(crate) model: AtmosphereModel,
    top: f32,
    depth: Vec<(f32, f32)>,
}

/// Colour added by the air and what remains of the light behind it.
#[derive(Debug, Clone, Copy)]
pub(crate) struct AirLight {
    pub(crate) scattered: Vec3,
    pub(crate) transmittance: Vec3,
}

pub(crate) fn exp3(v: Vec3) -> Vec3 {
    Vec3::new(exp_fast(v.x), exp_fast(v.y), exp_fast(v.z))
}

pub(crate) fn mul3(a: Vec3, b: Vec3) -> Vec3 {
    Vec3::new(a.x * b.x, a.y * b.y, a.z * b.z)
}

impl Atmosphere {
    pub(crate) fn new(model: AtmosphereModel) -> Self {
        let top = model.top();
        let mut depth = Vec::new();
        if model.is_visible() {
            depth.reserve(HEIGHTS * ANGLES);
            for height in 0..HEIGHTS {
                let t = height as f32 / (HEIGHTS - 1) as f32;
                let r = 1.0 + (top - 1.0) * t * t;
                for angle in 0..ANGLES {
                    let mu = angle_to_mu(angle as f32 / (ANGLES - 1) as f32);
                    depth.push(Self::integrate(&model, top, r, mu));
                }
            }
        }
        Self { model, top, depth }
    }

    fn integrate(model: &AtmosphereModel, top: f32, r: f32, mu: f32) -> (f32, f32) {
        let b = r * mu;
        let exit = -b + (b * b + top * top - r * r).max(0.0).sqrt();
        let steps = 48;
        let dt = exit / steps as f32;
        let (mut gas, mut haze) = (0.0, 0.0);
        for step in 0..steps {
            let t = (step as f32 + 0.5) * dt;
            // Below the ground the density keeps growing. That gives a smooth
            // terminator where a hard ground test would leave a step.
            let h = ((r * r + t * t + 2.0 * t * b).max(0.0).sqrt() - 1.0).max(-0.05);
            gas += (-h / model.scale_height).min(9.0).exp_det() * dt;
            haze += (-h / model.haze_height).min(9.0).exp_det() * dt;
        }
        (gas, haze)
    }

    fn sun_depth(&self, r: f32, mu: f32) -> (f32, f32) {
        let height = clamp01((r - 1.0) / (self.top - 1.0)).sqrt() * (HEIGHTS - 1) as f32;
        let angle = clamp01(mu_to_angle(mu)) * (ANGLES - 1) as f32;
        let (hi, ai) = (
            (height as usize).min(HEIGHTS - 2),
            (angle as usize).min(ANGLES - 2),
        );
        let (hf, af) = (height - hi as f32, angle - ai as f32);
        let at = |h: usize, a: usize| self.depth[h * ANGLES + a];
        let mix = |a: f32, b: f32, t: f32| a + (b - a) * t;
        let blend = |f: fn((f32, f32)) -> f32| {
            mix(
                mix(f(at(hi, ai)), f(at(hi, ai + 1)), af),
                mix(f(at(hi + 1, ai)), f(at(hi + 1, ai + 1)), af),
                hf,
            )
        };
        (blend(|d| d.0), blend(|d| d.1))
    }

    fn extinction(&self, gas: f32, haze: f32) -> Vec3 {
        self.model.rayleigh * gas + (self.model.mie + self.model.mie_absorption) * haze
    }

    /// Sunlight that reaches the ground where the sun stands at `mu`.
    pub(crate) fn sun_transmittance(&self, mu: f32) -> Vec3 {
        if self.depth.is_empty() {
            return Vec3::splat(1.0);
        }
        let (gas, haze) = self.sun_depth(1.0, mu);
        exp3(self.extinction(gas, haze) * -1.0)
    }

    /// Air between the viewer and the disc position `(x, y)`, looking along -z.
    pub(crate) fn view(&self, x: f32, y: f32, light: Vec3) -> AirLight {
        let clear = AirLight {
            scattered: Vec3::ZERO,
            transmittance: Vec3::splat(1.0),
        };
        let b2 = x * x + y * y;
        if self.depth.is_empty() || b2 >= self.top * self.top {
            return clear;
        }
        let near = (self.top * self.top - b2).sqrt();
        let far = if b2 < 1.0 { (1.0 - b2).sqrt() } else { -near };
        let dt = (near - far) / VIEW_STEPS as f32;
        // The view direction is -z, so light travelling to the viewer turns by
        // the angle between the sun direction and -z.
        let cos = -light.z;
        let rayleigh_phase = 0.75 * (1.0 + cos * cos);
        let g = self.model.anisotropy;
        let forward = (1.0 - g * g) / (1.0 + g * g - 2.0 * g * cos).max(1e-3).pow_det(1.5);
        let haze_phase = forward * 0.75 + 0.25;
        let (mut gas_sum, mut haze_sum) = (0.0, 0.0);
        let mut scattered = Vec3::ZERO;
        for step in 0..VIEW_STEPS {
            let z = near - (step as f32 + 0.5) * dt;
            let r = (b2 + z * z).sqrt();
            let h = (r - 1.0).max(0.0);
            let gas = exp_fast(-h / self.model.scale_height) * dt;
            let haze = exp_fast(-h / self.model.haze_height) * dt;
            gas_sum += gas;
            haze_sum += haze;
            let mu = (x * light.x + y * light.y + z * light.z) / r;
            let (sun_gas, sun_haze) = self.sun_depth(r, mu);
            let view_depth = self.extinction(gas_sum - gas * 0.5, haze_sum - haze * 0.5);
            let sun_depth = self.extinction(sun_gas, sun_haze);
            let once = exp3((view_depth + sun_depth) * -1.0);
            let again = exp3((view_depth * 0.6 + sun_depth * 0.22) * -1.0) * 0.30;
            let source =
                self.model.rayleigh * (gas * rayleigh_phase) + self.model.mie * (haze * haze_phase);
            let diffuse = self.model.rayleigh * gas + self.model.mie * haze;
            scattered += mul3(source, once) + mul3(diffuse, again);
        }
        AirLight {
            scattered,
            transmittance: exp3(self.extinction(gas_sum, haze_sum) * -1.0),
        }
    }
}

/// Angles are packed around the horizon, where the light changes fastest.
fn angle_to_mu(t: f32) -> f32 {
    let s = t * 2.0 - 1.0;
    s * s.abs()
}

fn mu_to_angle(mu: f32) -> f32 {
    (mu.signum() * mu.abs().sqrt() + 1.0) * 0.5
}
