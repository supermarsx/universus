//! Aerostat settlements. All dimensions in km. A low-pressure skimmer
//! under each platform feeds two rows of tanks through ringed intakes.
use super::{Block, Cell, Face, Heights, Vista, MAX_DEVELOPMENT};
use crate::globe::noise::{hash_cell, hash_unit3};
use crate::math::Vec3;

pub(super) fn build(eye: f32, seed: u32, development: u8) -> Vec<Block> {
    let mut parts = Vec::new();
    let stages = development.min(MAX_DEVELOPMENT) as usize;
    let sites = [
        (0.0, 2.4, 0.31),
        (-1.48, 3.8, 0.28),
        (1.72, 3.9, 0.33),
        (-1.35, 2.12, 0.40),
        (1.53, 2.35, 0.43),
    ];
    let side = if seed & 1 == 0 { 1.0 } else { -1.0 };
    for (i, (x, z, drop)) in sites.into_iter().take(stages).enumerate() {
        let age = stages - i;
        let x = side * x;
        let y = eye - drop;
        let mut drum = |dx: f32, dz: f32, r: f32, low: f32, high: f32, tone: f32| {
            parts.push(Block {
                left: x + dx - r,
                right: x + dx + r,
                front: z + dz - r,
                back: z + dz + r,
                foot: y + low,
                top: y + high,
                tone: if low < 0. { -tone } else { tone },
                round: true,
            });
        };
        // Layered carrier hull, keel, and paired collector pods below.
        drum(0., 0., 0.355, -0.063, 0., 0.35);
        drum(0., 0., 0.366, -0.024, -0.012, 0.93);
        drum(0., 0., 0.277, -0.094, -0.060, 0.10);
        for dx in [-0.19, 0.19] {
            drum(dx, -0.09, 0.047, -0.175, -0.04, 0.35);
            drum(dx, -0.09, 0.066, -0.190, -0.161, 0.85);
            drum(dx, -0.09, 0.053, -0.201, -0.183, 0.05);
            drum(dx, -0.09, 0.065, 0., 0.055, 0.9);
            drum(dx, -0.09, 0.048, 0.055, 0.070, 0.5);
        }
        // Paired growth rings, with stable heights when a new one is built.
        for j in 0..(2 + age * 2) {
            let r = hash_unit3(hash_cell(i as i32, 0, j as i32, seed));
            let dx = (j as f32 % 6.0 - 2.5) * 0.092;
            let dz = if j < 6 { 0.055 } else { 0.155 };
            let h = 0.045 + r.x * 0.14;
            drum(dx, dz, 0.039, 0., h, r.z);
            drum(dx, dz, 0.030, h, h + 0.013, r.y);
        }
        // The outer two carriers house low pressure domes and twin aerials.
        if i == 3 || i == 4 {
            for j in 0..10 {
                let t = j as f32 / 10.0;
                let r = 0.105 * (1.0 - t * t).sqrt();
                drum(0., -0.096, r, t * 0.105, (t + 0.1) * 0.105, -0.75);
            }
            for dx in [-0.16, 0.16] {
                drum(dx, 0.018, 0.012, 0., 0.19, 0.86);
                drum(dx, 0.018, 0.0019, 0.19, 0.28, 0.12);
            }
            continue;
        }
        let h = 0.145 + age as f32 * 0.047;
        drum(0., -0.042, 0.09, 0., h * 0.6, 0.56);
        drum(0., -0.042, 0.061, h * 0.6, h, 0.30);
        drum(0., -0.042, 0.073, h - 0.044, h - 0.022, 0.95);
        drum(0., -0.042, 0.016, h, h + 0.04, 0.10);
        drum(0., -0.042, 0.0019, h + 0.04, h + 0.084, 0.10);
    }
    parts
}

impl Vista {
    /// Intersect finite cylinders in two vertical slices. Unlike a land
    /// skyline there may be visible sky both above and below each building.
    pub(super) fn draw_platforms(&self, heights: &Heights, column: usize, line: &mut [Cell]) {
        let camera = &self.camera;
        let mut depths = vec![(f32::INFINITY, Vec3::ZERO); line.len() * 2];
        for shift in [-0.25, 0.25] {
            let at = column as f32 + shift;
            let across = camera.across(at);
            depths.fill((f32::INFINITY, Vec3::ZERO));
            for b in &self.platforms {
                let (front, back) = b.chord((0., 0.), (across, 1.));
                if front >= back {
                    continue;
                }
                let project = |level: f32, z: f32| {
                    (camera.horizon - (level - camera.eye) / (camera.pixel * z)) * 2.0
                };
                let top = project(b.top, front).min(project(b.top, back)).round() as usize;
                let bottom = project(b.foot, front).max(project(b.foot, back)).round() as usize;
                let bottom = bottom.min(depths.len());
                if top >= bottom {
                    continue;
                }
                for (offset, sample) in depths[top..bottom].iter_mut().enumerate() {
                    let sub = top + offset;
                    let row = sub / 2;
                    let slope = camera.slope(sub as f32 * 0.5 - 0.25);
                    let roof = if slope < 0.0 {
                        (b.top - camera.eye) / slope
                    } else {
                        0.
                    };
                    let z = front.max(roof);
                    if z >= sample.0 || z > back {
                        continue;
                    }
                    let face = if z > front { Face::Roof } else { Face::Front };
                    *sample = (z, self.light_block(heights, at, row, z, b, face).light);
                }
            }
            for (pair, cell) in depths.chunks_exact(2).zip(line.iter_mut()) {
                for &(z, colour) in pair {
                    if z.is_finite() {
                        cell.open -= 0.25;
                        cell.light += colour * 0.25;
                    }
                }
            }
        }
    }
}
