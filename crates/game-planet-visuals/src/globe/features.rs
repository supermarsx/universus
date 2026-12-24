//! Landform generators shared by the families: craters, fractures, gullies.

use super::det::Det;
use super::noise::{exp_fast, floor_i, hash_cell, hash_unit3, noise, wave, Lod};
use super::Rolls;
use crate::math::{clamp01, smoothstep, Vec3};

/// What the impacts at one point add up to.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct CraterField {
    /// Height change relative to the undamaged ground.
    pub(crate) height: f32,
    /// Bright, freshly thrown material.
    pub(crate) ejecta: f32,
    /// How far the point is inside a bowl.
    pub(crate) floor: f32,
}

/// Impact craters from basins down to pits. Every crater is a full circle on
/// the sphere, because its centre is projected onto the surface first.
pub(crate) fn craters(
    p: Vec3,
    first_frequency: f32,
    octaves: u32,
    density: f32,
    seed: u32,
    lod: Lod,
) -> CraterField {
    // A crater touches points up to REACH away from its projected centre, and
    // the projection moves the centre by at most SHELL. Together that stays
    // inside half a cell, so the eight nearest cells hold every candidate.
    const REACH: f32 = 0.42;
    const SHELL: f32 = 0.27;
    let mut field = CraterField::default();
    let mut frequency = first_frequency;
    for octave in 0..octaves {
        let resolved = lod.weight(frequency * 3.0);
        if resolved <= 0.0 {
            break;
        }
        let octave_seed = seed.wrapping_add(octave * 977 + 13);
        let q = p * frequency;
        let base = [floor_i(q.x - 0.5), floor_i(q.y - 0.5), floor_i(q.z - 0.5)];
        for corner in 0..8 {
            let (cx, cy, cz) = (
                base[0] + (corner & 1),
                base[1] + (corner >> 1 & 1),
                base[2] + (corner >> 2 & 1),
            );
            let h = hash_cell(cx, cy, cz, octave_seed);
            let centre = Vec3::new(cx as f32, cy as f32, cz as f32) + hash_unit3(h);
            let squared = centre.dot(centre);
            if squared > (frequency + SHELL).sq() || squared < (frequency - SHELL).sq() {
                continue;
            }
            let centre = centre * (frequency / squared.sqrt());
            let offset = q - centre;
            let distance2 = offset.dot(offset);
            if distance2 > REACH * REACH {
                continue;
            }
            let traits = hash_unit3(h.wrapping_mul(0x5851_F42D) ^ (h >> 7));
            if traits.x > density {
                continue;
            }
            let distance = distance2.sqrt();
            // Many small craters and few large ones, at every scale.
            let radius = 0.07 + 0.21 * traits.y * traits.y * traits.y;
            let fade = smoothstep(REACH, REACH * 0.62, distance);
            let wobble = noise(q * 3.1, octave_seed ^ 0x77) * 0.09;
            let d = distance / radius * (1.0 + wobble);
            let age = traits.z;
            // Large basins are relatively shallower than small bowls.
            let sag = 1.0 / (1.0 + 1.6 * radius / frequency * 4.0);
            // The oldest are worn down to faint rings.
            let depth = radius / frequency * (1.02 - 0.92 * age.sqrt() * age) * resolved * sag;
            let bowl = if d < 1.0 {
                let wall = d * d;
                (wall * wall * 0.45 + wall * 0.55 - 1.0).max(-0.70)
            } else {
                0.0
            };
            let rim_offset = (d - 1.0) / if d < 1.0 { 0.17 } else { 0.38 };
            let rim = exp_fast(-rim_offset * rim_offset) * 0.34;
            let peak = if traits.y > 0.40 && octave < 4 {
                exp_fast(-d * d * 44.0) * 0.32
            } else {
                0.0
            };
            field.height += depth * (bowl + rim + peak) * fade;
            field.floor = field
                .floor
                .max(smoothstep(1.0, 0.7, d) * resolved * (1.0 - age * 0.6));
            if age < 0.14 {
                // Rays: noise that varies around the crater, not outwards.
                let direction = offset * (1.0 / distance.max(1e-4));
                let ray = noise(direction * 4.5 + centre * 3.0, octave_seed ^ 0x3D)
                    + noise(q * 14.0, octave_seed ^ 0x4E) * 0.35;
                let ray = smoothstep(-0.10, 0.75, ray);
                let near = smoothstep(1.9, 0.9, d);
                let far = smoothstep(3.6, 1.0, d) * ray;
                let strength = (1.0 - age / 0.14).sqrt()
                    * resolved
                    * fade
                    * if octave > 4 { 0.35 } else { 1.0 };
                field.ejecta = field.ejecta.max((near * 0.6 + far * 0.7) * strength);
            }
        }
        frequency *= 1.72;
    }
    field.ejecta = field.ejecta.min(1.0);
    field
}

/// A young impact whose bright streaks reach far over older ground.
#[derive(Debug, Clone, Copy)]
pub(crate) struct RayCrater {
    centre: Vec3,
    radius: f32,
    /// Length of the rays in crater radii.
    reach: f32,
    strength: f32,
}

pub(crate) fn ray_craters(rolls: &mut Rolls, count: usize) -> Vec<RayCrater> {
    (0..count)
        .map(|index| {
            let y = rolls.range(-0.8, 0.8);
            let (s, c) = rolls.range(0.0, std::f32::consts::TAU).sin_cos_det();
            let ring = (1.0 - y * y).sqrt();
            let large = index < 2;
            RayCrater {
                centre: Vec3::new(ring * c, y, ring * s),
                radius: if large {
                    rolls.range(0.028, 0.050)
                } else {
                    rolls.range(0.010, 0.024)
                },
                reach: rolls.range(9.0, 17.0),
                strength: rolls.range(0.55, 1.0),
            }
        })
        .collect()
}

/// Height change and brightness of all ray craters at one point.
pub(crate) fn rays(p: Vec3, craters: &[RayCrater], seed: u32, lod: Lod) -> (f32, f32) {
    let (mut height, mut bright) = (0.0_f32, 0.0_f32);
    for (index, crater) in craters.iter().enumerate() {
        let offset = p - crater.centre;
        let distance = offset.length();
        let d = distance / crater.radius;
        if d > crater.reach {
            continue;
        }
        let seed = seed.wrapping_add(index as u32 * 71);
        let direction = offset * (1.0 / distance.max(1e-4));
        // Noise around the crater, not outwards, sharpened into spokes.
        let spokes = noise(direction * 5.0 + crater.centre * 7.0, seed) * 0.6
            + noise(direction * 12.0 + crater.centre * 5.0, seed ^ 0x9) * 0.55;
        let clumps = noise(p * 26.0, seed ^ 0x11) * 0.5 + noise(p * 61.0, seed ^ 0x12) * 0.35;
        let left = 1.0 - d / crater.reach;
        let ray = smoothstep(0.10, 0.62, spokes + clumps * 0.30 - 0.22 * (1.0 - left));
        let apron = smoothstep(3.4, 1.0, d + clumps);
        let light = (ray * left * left * 0.85).max(apron * 0.9);
        bright = bright.max(light * crater.strength);
        if d < 2.5 {
            let resolved = lod.weight(1.2 / crater.radius);
            let bowl = if d < 1.0 {
                (d * d - 1.0).max(-0.72)
            } else {
                0.0
            };
            let rim = (d - 1.0) / if d < 1.0 { 0.16 } else { 0.42 };
            let peak = exp_fast(-d * d * 40.0) * 0.30;
            let shape = bowl + exp_fast(-rim * rim) * 0.36 + peak;
            height += crater.radius * 0.55 * shape * resolved;
        }
    }
    (height, bright)
}

/// Distance to the nearest fracture between irregular plates (0 on the line),
/// and a random value for the plate itself.
pub(crate) fn plates(p: Vec3, seed: u32) -> (f32, f32) {
    let base = [floor_i(p.x), floor_i(p.y), floor_i(p.z)];
    let mut nearest = (f32::MAX, Vec3::ZERO, 0_u32);
    let mut second = (f32::MAX, Vec3::ZERO);
    for dz in -1..=1 {
        for dy in -1..=1 {
            for dx in -1..=1 {
                let (cx, cy, cz) = (base[0] + dx, base[1] + dy, base[2] + dz);
                let h = hash_cell(cx, cy, cz, seed);
                let site = Vec3::new(cx as f32, cy as f32, cz as f32) + hash_unit3(h);
                let offset = site - p;
                let d = offset.dot(offset);
                if d < nearest.0 {
                    second = (nearest.0, nearest.1);
                    nearest = (d, offset, h);
                } else if d < second.0 {
                    second = (d, offset);
                }
            }
        }
    }
    let across = (second.1 - nearest.1).normalize_or(Vec3::X);
    let edge = (nearest.1 + second.1).dot(across) * 0.5;
    (edge.max(0.0), (nearest.2 >> 8 & 0xFFFF) as f32 / 65535.0)
}

/// Plating of a built shell. Large plates in rows around the axis are cut in
/// two again and again across their longer side, so sizes and directions vary.
/// Returns how much of a joint this is, and a random rise and tone.
pub(crate) fn hull(p: Vec3, seed: u32, lod: Lod) -> (f32, f32, f32) {
    const ROWS: f32 = 3.2;
    let latitude = p.y.clamp(-0.9999, 0.9999);
    // Close enough to the arc sine to keep the rows about equally high.
    let lift = latitude * (1.0 + 0.5708 * latitude * latitude * latitude.abs());
    let y = lift * ROWS;
    let row = floor_i(y);
    let ring = (1.0 - latitude * latitude).sqrt();
    let h = hash_cell(row, 17, 5, seed);
    let long = 1.1 + (h & 3) as f32 * 0.35;
    let count = floor_i((ring * ROWS * std::f32::consts::TAU / long).max(3.0)) + 1;
    let x = (turns(p.z, p.x) + (h >> 8 & 0xFF) as f32 / 256.0) * count as f32;
    let column = floor_i(x).rem_euclid(count);
    // Place in the plate and its size, in units of the sphere's radius.
    let (mut width, mut height) = (long / ROWS, 1.0 / ROWS);
    let mut at = ((x - floor_i(x) as f32) * width, (y - row as f32) * height);
    let mut id = hash_cell(column, row, 3, seed);
    let (mut joint, mut rise, mut tone) = (0.0_f32, 0.0, 0.0);
    let (mut gap, mut share) = (0.0042_f32, 0.80_f32);
    let mut edge = at.0.min(width - at.0).min(at.1).min(height - at.1);
    for depth in 0..11 {
        let resolved = lod.weight(0.55 / width.min(height));
        if resolved <= 0.0 {
            break;
        }
        // A joint thinner than a pixel gets paler instead of breaking up.
        let wide = gap.max(0.55 / lod.max_frequency);
        joint = joint.max(smoothstep(wide, wide * 0.4, edge) * share * resolved * (gap / wide));
        let value = hash_unit3(id);
        rise += (value.x - 0.5) * share * resolved * 0.30;
        tone += (value.y - 0.5) * share * resolved * 0.34;
        // Some plates stay whole.
        if depth > 2 && value.z < 0.13 {
            break;
        }
        let cut = 0.30 + 0.40 * hash_unit3(id ^ 0x5bd1_e995).x;
        let (place, side) = if width > height {
            (&mut at.0, &mut width)
        } else {
            (&mut at.1, &mut height)
        };
        let seam = *side * cut;
        edge = (*place - seam).abs();
        let second = *place > seam;
        if second {
            *place -= seam;
            *side -= seam;
        } else {
            *side = seam;
        }
        id = hash_cell(id as i32, i32::from(second), depth, seed);
        gap *= 0.80;
        share *= 0.90;
    }
    (joint, rise, tone)
}

/// Angle of `(x, y)` in full turns, `0..1`.
fn turns(y: f32, x: f32) -> f32 {
    let (ax, ay) = (x.abs(), y.abs());
    let t = ax.min(ay) / ax.max(ay).max(1e-9);
    let t2 = t * t;
    let eighth = t * (0.159_09 - t2 * (0.051_94 - t2 * (0.025_0 - t2 * 0.007_15)));
    let quarter = if ay > ax { 0.25 - eighth } else { eighth };
    let half = if x < 0.0 { 0.5 - quarter } else { quarter };
    if y < 0.0 {
        1.0 - half
    } else {
        half
    }
}

/// Drainage gullies that run down the local slope and branch at finer scales.
///
/// Each lattice cell carries a stripe pattern lined up with the slope there;
/// blending neighbouring cells gives continuous, forking channels.
pub(crate) fn gullies(
    p: Vec3,
    gradient: Vec3,
    first_frequency: f32,
    octaves: u32,
    seed: u32,
    lod: Lod,
) -> f32 {
    gullies_on(
        p,
        p.normalize(),
        gradient,
        first_frequency,
        octaves,
        seed,
        lod,
    )
}

/// The same on ground whose upward direction is `normal`.
pub(crate) fn gullies_on(
    p: Vec3,
    normal: Vec3,
    gradient: Vec3,
    first_frequency: f32,
    octaves: u32,
    seed: u32,
    lod: Lod,
) -> f32 {
    let mut slope = gradient - normal * gradient.dot(normal);
    let steepness = slope.length();
    if steepness < 1e-3 {
        return 0.0;
    }
    slope = slope / steepness;
    let mut frequency = first_frequency;
    let mut amplitude = 1.0;
    let mut total = 0.0;
    for octave in 0..octaves {
        let resolved = lod.weight(frequency * 1.6);
        if resolved <= 0.0 {
            break;
        }
        let across = normal.cross(slope).normalize_or(Vec3::X);
        let q = p * frequency;
        let base = [floor_i(q.x), floor_i(q.y), floor_i(q.z)];
        let octave_seed = seed.wrapping_add(octave * 53);
        let (mut value, mut turn, mut weights) = (0.0, 0.0, 1e-5);
        for corner in 0..8 {
            let (cx, cy, cz) = (
                base[0] + (corner & 1),
                base[1] + (corner >> 1 & 1),
                base[2] + (corner >> 2 & 1),
            );
            let jitter = hash_unit3(hash_cell(cx, cy, cz, octave_seed));
            let site =
                Vec3::new(cx as f32, cy as f32, cz as f32) + (jitter - Vec3::splat(0.5)) * 0.4;
            let offset = q - site;
            let fall = 1.0 - offset.dot(offset) * 1.2;
            if fall <= 0.0 {
                continue;
            }
            let weight = fall * fall * fall;
            let (sine, cosine) = wave(offset.dot(across) * 1.21);
            value += cosine * weight;
            turn -= sine * weight;
            weights += weight;
        }
        value /= weights;
        turn /= weights;
        total += value * amplitude * resolved;
        // The side walls of this gully steer the next, finer set.
        slope = (slope + across * (turn * 0.9)).normalize_or(slope);
        amplitude *= 0.49;
        frequency *= 2.1;
    }
    total * clamp01(steepness * 0.8)
}

/// Towns as points of light, many small ones around fewer large ones.
pub(crate) fn towns(p: Vec3, density: f32, seed: u32, lod: Lod) -> f32 {
    if density <= 0.01 {
        return 0.0;
    }
    let mut light = 0.0;
    let mut frequency = 34.0;
    for octave in 0..4_u32 {
        let resolved = lod.weight(frequency);
        if resolved <= 0.0 {
            break;
        }
        // A lamp smaller than a pixel still lights that pixel. Without this the
        // larger towns vanish from small globes.
        let least = if octave < 2 {
            (0.5 * frequency / lod.max_frequency).min(0.25)
        } else {
            0.0
        };
        let q = p * frequency;
        let base = [floor_i(q.x - 0.5), floor_i(q.y - 0.5), floor_i(q.z - 0.5)];
        for corner in 0..8 {
            let (cx, cy, cz) = (
                base[0] + (corner & 1),
                base[1] + (corner >> 1 & 1),
                base[2] + (corner >> 2 & 1),
            );
            let h = hash_cell(cx, cy, cz, seed.wrapping_add(octave * 61));
            let traits = hash_unit3(h.wrapping_mul(0x5851_F42D) ^ (h >> 7));
            if traits.x > density {
                continue;
            }
            let site = Vec3::new(cx as f32, cy as f32, cz as f32) + hash_unit3(h);
            let offset = q - site;
            let spread = (0.07 + 0.12 * traits.y * traits.y).max(least);
            let near = offset.dot(offset) / (spread * spread);
            light += exp_fast(-near) * (0.35 + 0.65 * traits.z) * resolved;
        }
        frequency *= 2.05;
    }
    light
}
