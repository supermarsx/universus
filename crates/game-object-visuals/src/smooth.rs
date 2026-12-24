//! Takes the grain out of a path traced picture without touching its edges.
//!
//! Neighbours are averaged only as far as they show the same surface, and only
//! as much as the light there still varies from path to path. What a surface
//! looks like is divided out before and multiplied in after, so that seams,
//! paint and dirt stay as sharp as they were drawn.

use crate::math::{exp, v3, V3};
use crate::picture::Pixel;

/// What the first surfaces under a pixel are like.
#[derive(Debug, Clone, Copy, Default)]
pub struct Traits {
    pub colour: V3,
    pub normal: V3,
    pub depth: f32,
    /// Of the brightness of the pixel, as the mean of all its paths.
    pub variance: f32,
    /// In a layer: the share of paths that met the ground, and how much light
    /// was left there.
    pub ground: f32,
    pub kept: f32,
}

fn floor_of(colour: V3) -> V3 {
    colour + v3(0.02, 0.02, 0.02)
}

/// `reach` is the difference in depth that counts as another surface.
pub fn smooth(pixels: &mut [Pixel], traits: &[Traits], side: usize, reach: f32) {
    let mut light: Vec<(V3, f32)> = pixels
        .iter()
        .zip(traits)
        .map(|(p, t)| {
            let base = floor_of(t.colour);
            let k = 1.0 / base.luma().max(0.02);
            (
                v3(p[0] / base.x, p[1] / base.y, p[2] / base.z),
                t.variance * k * k,
            )
        })
        .collect();
    // Weights of a small bell curve, applied with growing holes.
    let bell = [0.375_f32, 0.25, 0.0625];
    for round in 0..4 {
        let step = 1_isize << round;
        let before = light.clone();
        // The variance itself is grainy; its near neighbourhood is steadier.
        let steady = |at: usize| {
            let (x, y) = ((at % side) as isize, (at / side) as isize);
            let (mut sum, mut total) = (0.0, 0.0);
            for dy in -1..=1_isize {
                for dx in -1..=1_isize {
                    let (nx, ny) = (x + dx, y + dy);
                    if nx < 0 || ny < 0 || nx >= side as isize || ny >= side as isize {
                        continue;
                    }
                    let weight = bell[dx.unsigned_abs()] * bell[dy.unsigned_abs()];
                    sum += before[ny as usize * side + nx as usize].1 * weight;
                    total += weight;
                }
            }
            sum / total
        };
        for y in 0..side as isize {
            for x in 0..side as isize {
                let at = y as usize * side + x as usize;
                let here = &traits[at];
                if pixels[at][3] < 0.999 || here.depth <= 0.0 {
                    continue;
                }
                let own = before[at].0;
                let bright = own.luma();
                let spread = 2.6 * (steady(at).max(0.0)).sqrt() + 1e-3;
                let (mut sum, mut variance, mut total) = (V3::default(), 0.0, 0.0);
                for dy in -2..=2_isize {
                    for dx in -2..=2_isize {
                        let (nx, ny) = (x + dx * step, y + dy * step);
                        if nx < 0 || ny < 0 || nx >= side as isize || ny >= side as isize {
                            continue;
                        }
                        let other = ny as usize * side + nx as usize;
                        let there = &traits[other];
                        if pixels[other][3] < 0.999 || there.depth <= 0.0 {
                            continue;
                        }
                        let turn = here.normal - there.normal;
                        let tint = here.colour - there.colour;
                        let far = (here.depth - there.depth).abs() / reach;
                        let tone = (bright - before[other].0.luma()).abs() / spread;
                        let apart = turn.dot(turn) * 18.0 + tint.dot(tint) * 25.0 + far + tone;
                        let weight =
                            bell[dx.unsigned_abs()] * bell[dy.unsigned_abs()] * exp(-apart);
                        sum = sum + before[other].0 * weight;
                        variance += before[other].1 * weight * weight;
                        total += weight;
                    }
                }
                light[at] = (sum * (1.0 / total), variance / (total * total));
            }
        }
    }
    for ((pixel, traits), (light, _)) in pixels.iter_mut().zip(traits).zip(light) {
        if pixel[3] < 0.999 || traits.depth <= 0.0 {
            continue;
        }
        let base = floor_of(traits.colour);
        let colour = light * base;
        (pixel[0], pixel[1], pixel[2]) = (colour.x, colour.y, colour.z);
    }
}
