//! The cloud sea of a giant, marched as a real volume so that its heads are
//! soft, bright towards the sun and deep between.

use super::{fall, Heights, Vista, FARTHEST};
use crate::globe::atmosphere::mul3;
use crate::globe::det::Det;
use crate::globe::noise::{exp_fast, noise, turn, Lod};
use crate::math::{clamp01, smoothstep, Vec3};

/// Thickness of the ragged zone around the mean cloud top, in km.
const FRINGE: f32 = 0.34;

impl Vista {
    fn cloud_density(&self, top: f32, p: Vec3, lod: Lod, octaves: u32) -> f32 {
        let under = (top - p.y) / FRINGE;
        if under < -1.2 {
            return 0.0;
        }
        if under > 2.6 {
            return 1.0;
        }
        // Round heads with creases between them, in three dimensions.
        let mut q = self.scene.shape.point(p.x, p.z);
        q.y += p.y * 1.25;
        let mut q = q * 0.62;
        let (mut frequency, mut amplitude, mut sum) = (0.62_f32, 1.0_f32, 0.0_f32);
        for octave in 0..octaves {
            let weight = lod.weight(frequency);
            if weight <= 0.0 {
                break;
            }
            let n = noise(q, self.seed ^ (0xD0 + octave));
            sum += ((n * n + 0.004).sqrt() * 2.1 - 0.62) * amplitude * weight;
            frequency *= 2.13;
            amplitude *= 0.50;
            q = turn(q) * 2.13;
        }
        clamp01(under + sum * 1.15)
    }

    /// Light of the cloud sea along `d`, and how much of the view it covers.
    pub(super) fn cloud_sea(&self, heights: &Heights, d: Vec3, jitter: f32) -> (Vec3, f32) {
        let camera = &self.camera;
        let sky = &self.sky;
        let sun = sky.sun;
        let toward = clamp01(d.dot(sun));
        // Bright rims against the sun, plain white away from it.
        let phase = 0.80 + 1.5 * toward.sq().sq().sq() + 0.25 * toward;
        let mut light = Vec3::ZERO;
        let mut clear = 1.0_f32;
        let mut distance = camera.nearest.max(0.05) * (1.0 + jitter * 0.02);
        let mut reached = 0.0;
        let mut tint = None;
        for _ in 0..260 {
            let z = d.z * distance;
            if z > FARTHEST * 0.97 {
                break;
            }
            let p = Vec3::new(d.x * distance, camera.eye + d.y * distance + fall(z), z);
            if d.y > 0.0 && p.y > camera.eye + 1.5 {
                break;
            }
            let top = heights.over(p.x, z) + fall(z);
            let above = p.y - top - FRINGE * 1.2;
            let fine = 0.0042 * distance + 0.012;
            if above > 0.0 {
                distance += (above * 0.7).max(fine);
                continue;
            }
            let lod = self.lod(z);
            let density = self.cloud_density(top, p, lod, 6);
            let step = fine * 1.7;
            if density > 0.01 {
                let mut depth = 0.0;
                let mut before = 0.0;
                for hop in [0.05_f32, 0.14, 0.32, 0.70, 1.5] {
                    let q = p + sun * hop;
                    if q.z > camera.nearest && q.z < FARTHEST {
                        let top = heights.over(q.x, q.z) + fall(q.z);
                        depth += self.cloud_density(top, q, lod, 3) * (hop - before);
                    }
                    before = hop;
                }
                let sunny = exp_fast(-depth * 6.5) * 0.72 + exp_fast(-depth * 1.3) * 0.28;
                let deep = (top + FRINGE * 0.3 - p.y).max(0.0);
                let open = 0.22 + 0.78 * exp_fast(-deep * 2.4);
                let paint = *tint.get_or_insert_with(|| {
                    let ground = self.scene.shape.at(p.x, z, lod);
                    self.scene
                        .paint_cloud(self.scene.shape.point(p.x, z), &ground, lod)
                });
                let shade = sky.sunlight * (sunny * phase * (0.45 + 0.55 * density))
                    + sky.ambient * (open * 1.15);
                let colour = mul3(paint.albedo, shade) + paint.glow * (1.0 - open);
                let opacity = 1.0 - exp_fast(-density * step * 13.0);
                light += colour * (clear * opacity);
                reached += distance * clear * opacity;
                clear *= 1.0 - opacity;
                if clear < 0.01 {
                    break;
                }
            }
            distance += step;
        }
        let cover = 1.0 - clear;
        if cover < 0.004 {
            return (Vec3::ZERO, 0.0);
        }
        let mean = reached / cover;
        let through = sky.air.clear(mean, camera.eye * 0.5);
        // The far edge of the sea dissolves into the sky.
        let through = through * smoothstep(FARTHEST, FARTHEST * 0.35, mean);
        let glow = sky.glow(Vec3::new(d.x, d.y.max(0.0) + 0.012, d.z).normalize());
        let light = mul3(light, through) + mul3(glow, Vec3::splat(1.0) - through) * cover;
        (light, cover)
    }
}
