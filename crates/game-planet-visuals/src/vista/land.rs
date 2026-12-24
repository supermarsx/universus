//! The shape of the ground around the viewer. Lengths are in kilometres; `x`
//! runs to the right and `z` away from the viewer.

use super::town::FARTHEST_BLOCK;
use crate::globe::det::Det;
use crate::globe::features::gullies_on;
use crate::globe::noise::{
    eroded_fbm, exp_fast, fbm, floor_i, hash_cell, hash_unit3, noise, ridged, Lod,
};
use crate::math::{clamp01, smoothstep, Vec3};

/// How far the slope around a settlement goes, in radii of it.
const SETTLED_REACH: f32 = 1.7;

/// Buildings of the player, or the endless city of a built world.
#[derive(Debug, Clone, Copy)]
pub(super) struct Town {
    pub(super) x: f32,
    pub(super) z: f32,
    pub(super) radius: f32,
    pub(super) tallest: f32,
    /// Chance that a plot is built on.
    pub(super) filled: f32,
    /// Sealed domes in place of open towns.
    pub(super) domes: bool,
    /// Height of the levelled site.
    pub(super) level: f32,
    /// Reach of the quarter that the player lives in, inside an endless city.
    pub(super) quarter: f32,
}

#[derive(Debug, Clone, Copy)]
pub(super) struct Shape {
    pub(super) seed: u32,
    pub(super) origin: (f32, f32),
    /// Half width of the valley at the viewer, and its growth with distance.
    pub(super) valley: (f32, f32),
    pub(super) bend: f32,
    /// Raises the left (negative) or right side.
    pub(super) lean: f32,
    /// Height of the ranges beside and behind the valley.
    pub(super) flanks: f32,
    pub(super) horizon: f32,
    /// Distance of the closing range.
    pub(super) reach: f32,
    /// Size of the mountains, in cycles per km.
    pub(super) grain: f32,
    /// 0 for rounded hills, 1 for sharp crests.
    pub(super) sharp: f32,
    pub(super) hills: f32,
    pub(super) mesa: f32,
    pub(super) dunes: f32,
    pub(super) craters: f32,
    pub(super) boulders: f32,
    /// Depth of the fractures in ice or lava crust.
    pub(super) cracks: f32,
    pub(super) crack_scale: f32,
    pub(super) water: Option<f32>,
    pub(super) trees: f32,
    pub(super) tree_line: f32,
    pub(super) town: Option<Town>,
    /// Cloud tops instead of ground.
    pub(super) deck: bool,
}

/// One point of the ground.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct Ground {
    pub(super) h: f32,
    /// How far up the mountains the point belongs, `0..1`.
    pub(super) belt: f32,
    /// Share of tree cover.
    pub(super) trees: f32,
    /// Random value of the tree, boulder or building here.
    pub(super) tone: f32,
    /// 1 on a building, 2 on a dome.
    pub(super) built: f32,
    /// Height above the foot of the building.
    pub(super) storey: f32,
    /// Closeness to a fracture, `0..1`.
    pub(super) crack: f32,
    /// Sand cover.
    pub(super) sand: f32,
}

impl Shape {
    pub(super) fn point(&self, x: f32, z: f32) -> Vec3 {
        Vec3::new(x + self.origin.0, 31.7, z + self.origin.1)
    }

    pub(super) fn at(&self, x: f32, z: f32, lod: Lod) -> Ground {
        if self.deck {
            return self.cloud_tops(x, z, lod);
        }
        let mut ground = self.wild(x, z, lod);
        if let Some(town) = &self.town {
            self.settle(&mut ground, town, x, z, lod);
        }
        ground
    }

    fn wild(&self, x: f32, z: f32, lod: Lod) -> Ground {
        let s = self.seed;
        let p = self.point(x, z);
        let centre = noise(Vec3::new(3.1, 0.7, z * 0.085), s ^ 0x01) * self.bend * (1.0 + z * 0.16);
        let u = (x - centre) / (self.valley.0 + self.valley.1 * z);
        let rough_edge = fbm(p, 0.11, 3, 0.5, s ^ 0x02, lod) * 0.55;
        let side = u.abs() + u * self.lean + rough_edge;
        let flank = smoothstep(0.35, 1.9, side) * smoothstep(0.7, 4.8, z);
        let back = smoothstep(self.reach * 0.55, self.reach * 1.25, z + rough_edge * 9.0);
        let lift = ((flank * self.flanks).max(back * self.horizon) - 0.002).max(0.0);
        let belt = clamp01(flank.max(back));

        let (rolling, slope) = eroded_fbm(p, self.grain, 12, 0.44, s ^ 0x03, lod);
        let mut mountain = 0.0;
        if lift > 0.0 {
            let twist = Vec3::new(
                fbm(p, self.grain * 1.7, 3, 0.5, s ^ 0x11, lod),
                0.0,
                fbm(p, self.grain * 1.7, 3, 0.5, s ^ 0x12, lod),
            );
            let crest = ridged(
                p + twist * (0.22 / self.grain),
                self.grain * 1.15,
                9,
                0.415,
                s ^ 0x04,
                lod,
            );
            let mass = clamp01(0.52 + rolling * 0.62);
            let peaks =
                mass * (1.0 - self.sharp) + (0.15 + 0.85 * mass) * crest * self.sharp * 1.15;
            let gully = gullies_on(
                p,
                Vec3::Y,
                Vec3::new(slope.x, 0.0, slope.z) * (0.9 / self.grain),
                self.grain * 7.0,
                3,
                s ^ 0x05,
                lod,
            );
            mountain = lift * (peaks + gully * 0.030 * (0.3 + self.sharp));
        }
        let hills = fbm(p, 0.42, 9, 0.44, s ^ 0x06, lod);
        let mut h = mountain + (hills * 0.8 + 0.12) * self.hills * (1.0 - belt * 0.4);
        // The valley floor dips towards its axis, where water gathers.
        h += (smoothstep(0.0, 1.3, side) - 0.45) * self.hills * 0.9;

        if self.mesa > 0.0 {
            let step = 0.13;
            let raw = h / step + noise(p * 0.7, s ^ 0x13) * 0.35;
            let whole = floor_i(raw) as f32;
            let part = raw - whole;
            let cut = whole + smoothstep(0.42, 0.66, part) * 0.86 + part * 0.14;
            h += (cut - raw) * step * self.mesa * smoothstep(0.02, 0.12, h + 0.04);
        }
        // Ground is never smooth: broken slabs, soil and scree.
        let scree = fbm(p, 7.0, 7, 0.46, s ^ 0x07, lod);
        h += scree * (0.0040 + 0.008 * belt * self.sharp) * (1.0 - self.dune_cover(p, belt) * 0.9);

        let mut ground = Ground {
            h,
            belt,
            ..Ground::default()
        };
        if self.dunes > 0.0 {
            let cover = self.dune_cover(p, belt);
            ground.sand = cover;
            if cover > 0.0 {
                ground.h += self.dune(p, lod) * self.dunes * cover;
            }
        }
        if self.craters > 0.0 {
            let (dent, tone) = craters(p, self.craters, s ^ 0x08, lod);
            ground.h += dent;
            ground.tone = tone;
        }
        if self.cracks > 0.0 {
            let bend = Vec3::new(noise(p * 1.1, s ^ 0x14), 0.0, noise(p * 1.1, s ^ 0x15)) * 0.22;
            let fine = Vec3::new(noise(p * 6.0, s ^ 0x16), 0.0, noise(p * 6.0, s ^ 0x17)) * 0.035;
            for (level, scale) in [1.0_f32, 3.7].into_iter().enumerate() {
                let scale = scale * self.crack_scale;
                let resolved = lod.weight(scale * 3.0);
                if resolved <= 0.0 {
                    break;
                }
                let flat = (p + bend + fine) * scale;
                let (edge, tone) = floes(flat.x, flat.z, s ^ (0x20 + level as u32));
                let width = if level == 0 { 0.075 } else { 0.065 };
                let line = smoothstep(width, width * 0.10, edge) * resolved;
                let line = line * smoothstep(0.75, 0.25, belt) * if level == 0 { 1.0 } else { 0.6 };
                ground.crack = ground.crack.max(line);
                if level == 0 {
                    let inner = smoothstep(0.0, width, edge);
                    ground.h += (tone - 0.5) * self.cracks * 0.8 * inner * (1.0 - belt);
                }
            }
            ground.h -= ground.crack * self.cracks;
        }
        if self.boulders > 0.0 {
            for (cell, size) in [(0.075_f32, 0.016_f32), (0.021, 0.0045), (0.0065, 0.0014)] {
                let resolved = lod.weight(2.0 / size);
                if resolved <= 0.0 {
                    break;
                }
                let (rise, tone) = stones(p, cell, size, self.boulders, s ^ 0x09);
                if rise > 0.0 {
                    let chip = 1.0 + noise(p * (1.3 / size), s ^ 0x0A) * 0.35;
                    ground.h += rise * chip * resolved * (1.0 - ground.sand * 0.8);
                    ground.tone = tone;
                }
            }
        }
        if self.trees > 0.0 {
            self.plant(&mut ground, p, lod);
        }
        ground
    }

    fn dune_cover(&self, p: Vec3, belt: f32) -> f32 {
        if self.dunes <= 0.0 {
            return 0.0;
        }
        smoothstep(0.55, 0.10, belt + noise(p * 0.21, self.seed ^ 0x18) * 0.35)
    }

    /// Long windward slopes that end in a sharp crest and a steep slip face.
    fn dune(&self, p: Vec3, lod: Lod) -> f32 {
        let s = self.seed;
        let turn = ((s >> 9 & 0xFF) as f32 / 255.0 - 0.5) * 1.6;
        let (sine, cosine) = turn.sin_cos_det();
        let mut total = 0.0;
        for (level, (length, share)) in [(0.62_f32, 1.0_f32), (0.19, 0.24), (0.0045, 0.0032)]
            .into_iter()
            .enumerate()
        {
            let resolved = lod.weight(2.2 / length);
            if resolved <= 0.0 {
                break;
            }
            let sway = noise(p * (0.42 / length), s ^ (0x30 + level as u32)) * 0.55
                + noise(p * (1.1 / length), s ^ (0x33 + level as u32)) * 0.16;
            let along = (p.x * cosine + p.z * sine) / length + sway * 1.5;
            let t = along - floor_i(along) as f32;
            let wave = if t < 0.74 {
                let up = t / 0.74;
                up * up * (1.7 - 0.7 * up)
            } else {
                let down = (1.0 - t) / 0.26;
                down * down * (3.0 - 2.0 * down)
            };
            let patch =
                0.45 + 0.75 * clamp01(0.5 + noise(p * (0.33 / length), s ^ (0x36 + level as u32)));
            total += wave * share * patch * resolved;
        }
        total
    }

    fn plant(&self, ground: &mut Ground, p: Vec3, lod: Lod) {
        let s = self.seed;
        let shore = self.water.unwrap_or(-9.0);
        let wood = fbm(p, 0.55, 6, 0.55, s ^ 0x40, lod);
        let low = smoothstep(
            self.tree_line + 0.12,
            self.tree_line - 0.12,
            ground.h + wood * 0.10,
        );
        let dry = smoothstep(shore + 0.004, shore + 0.018, ground.h);
        let cover =
            smoothstep(0.62 - self.trees * 1.05, 0.95 - self.trees * 1.05, wood) * low * dry;
        if cover <= 0.01 {
            return;
        }
        ground.trees = cover;
        const CELL: f32 = 0.0078;
        const TALL: f32 = 0.0088;
        let resolved = lod.weight(2.4 / CELL);
        let mut crown = 0.0_f32;
        if resolved > 0.0 {
            let (qx, qz) = (p.x / CELL, p.z / CELL);
            let (bx, bz) = (floor_i(qx - 0.5), floor_i(qz - 0.5));
            let lobes = noise(p * 230.0, s ^ 0x45) + noise(p * 560.0, s ^ 0x46) * 0.5;
            // Undergrowth fills the gaps between the crowns.
            crown = (0.20 + lobes * 0.16) * smoothstep(0.35, 0.75, cover);
            ground.tone = 0.15;
            let firs = clamp01(0.45 + noise(p * 2.3, s ^ 0x47) * 1.1);
            for corner in 0..4 {
                let (cx, cz) = (bx + (corner & 1), bz + (corner >> 1));
                let r = hash_unit3(hash_cell(cx, 9, cz, s ^ 0x41));
                if r.z > cover * 1.25 {
                    continue;
                }
                let (dx, dz) = (
                    qx - cx as f32 - r.x * 0.6 - 0.2,
                    qz - cz as f32 - r.y * 0.6 - 0.2,
                );
                // Crowns are lobed, of many sizes, round or pointed.
                let t = hash_unit3(hash_cell(cx, 10, cz, s ^ 0x44));
                let wide = 0.30 + 0.30 * t.x;
                let d2 = (dx * dx + dz * dz) / (wide * wide) * (1.0 + lobes * 0.55);
                if d2 < 1.0 {
                    let leaf = noise(p * 420.0, s ^ 0x42) * 0.26 * lod.weight(420.0)
                        + noise(p * 1100.0, s ^ 0x43) * 0.14 * lod.weight(1100.0);
                    let round = (1.0 - d2).sqrt() * (0.40 + 0.55 * t.y);
                    let spire = (1.0 - d2.sqrt()) * (0.85 + 0.75 * t.y);
                    let top = if t.z < firs { spire } else { round } + leaf;
                    if top > crown {
                        crown = top;
                        ground.tone = r.x * 0.5 + r.z * 0.5;
                    }
                }
            }
        }
        // Forests too far away to show single trees keep their mean height.
        let mean = 0.62 * cover;
        ground.h += TALL * (mean + (crown - mean) * resolved);
        let here = f32::from(u8::from(crown > 0.0));
        ground.trees = cover + (here - cover) * resolved;
    }

    fn settle(&self, ground: &mut Ground, town: &Town, x: f32, z: f32, lod: Lod) {
        let (dx, dz) = (x - town.x, z - town.z);
        let d = (dx * dx + dz * dz).sqrt() / town.radius;
        // A long slope, or the levelled ground would stand there like a table.
        if d > SETTLED_REACH {
            return;
        }
        let open = smoothstep(SETTLED_REACH, 0.95, d);
        if town.radius < 50.0 {
            ground.h += (town.level - ground.h) * open;
        }
        if ground.h < self.water.unwrap_or(-9.0) + 0.002 || d > 1.0 {
            return;
        }
        ground.trees *= 1.0 - open;
        let s = self.seed;
        if town.domes {
            const CELL: f32 = 0.105;
            let (qx, qz) = (x / CELL, z / CELL);
            let (cx, cz) = (floor_i(qx), floor_i(qz));
            let h = hash_cell(cx, 21, cz, s ^ 0x60);
            let r = hash_unit3(h);
            let core = exp_fast(-d * d * 2.0);
            if r.x > town.filled * (0.35 + 0.65 * core) * 0.75 {
                return;
            }
            let t = hash_unit3(h.wrapping_mul(0x5851_F42D) ^ (h >> 7));
            let wide = 0.12 + 0.36 * t.y * t.y * (0.4 + 0.6 * core);
            let room = 0.48 - wide;
            let (px, pz) = (
                qx - cx as f32 - 0.5 - (t.x - 0.5) * 2.0 * room,
                qz - cz as f32 - 0.5 - (t.z - 0.5) * 2.0 * room,
            );
            let d2 = (px * px + pz * pz) / (wide * wide);
            if d2 < 1.0 {
                let rise = (1.0 - d2) * (1.0 + d2 * 0.45) * wide * CELL * 0.72;
                ground.h += rise;
                ground.built = 2.0;
                ground.storey = rise;
                ground.tone = r.z;
            }
        } else if town.radius > 50.0 && z > FARTHEST_BLOCK {
            // The city goes on as a rough crust until it fades in the haze.
            let p = self.point(x, z);
            let rough = fbm(p, 1.4, 4, 0.7, s ^ 0x61, lod);
            let hill = 0.5 + noise(p * 0.45, s ^ 0x60 ^ 0x5) * 0.9;
            let far = smoothstep(FARTHEST_BLOCK, FARTHEST_BLOCK * 1.05, z);
            ground.h += town.tallest * (0.05 + 0.34 * hill.max(0.0) * clamp01(0.4 + rough)) * far;
        }
    }

    fn cloud_tops(&self, x: f32, z: f32, lod: Lod) -> Ground {
        let s = self.seed;
        let p = self.point(x, z);
        // Lanes along the wind, with towers where air wells up.
        let sway = noise(p * 0.030, s ^ 0x01) * 5.0;
        let lane = noise(Vec3::new(p.x * 0.012, 2.0, (p.z + sway) * 0.075), s ^ 0x02);
        let broad = fbm(p, 0.060, 4, 0.5, s ^ 0x03, lod);
        let up = smoothstep(0.05, 0.75, noise(p * 0.052, s ^ 0x04) + broad * 0.3);
        let puff = |frequency: f32, octaves: u32, seed: u32| {
            let mut q = p * frequency;
            let mut f = frequency;
            let (mut sum, mut amplitude) = (0.0, 1.0);
            for octave in 0..octaves {
                let weight = lod.weight(f);
                if weight <= 0.0 {
                    break;
                }
                // Creases between round heads, as in heaped cloud.
                let n = noise(q, seed ^ octave);
                let head = 1.0 - ((n * n + 0.012).sqrt() * 1.9).min(1.0);
                sum += (0.62 - head) * amplitude * weight;
                amplitude *= 0.43;
                f *= 2.07;
                q = crate::globe::noise::turn(q) * 2.07;
            }
            sum
        };
        let heads = puff(0.21, 4, s ^ 0x05);
        let h = lane * 0.70 + broad * 0.45 + up * (0.70 + heads * 0.75) + heads * 0.20;
        Ground {
            h,
            belt: up,
            tone: clamp01(0.5 + lane * 0.8 + broad * 0.4),
            sand: clamp01(0.5 + heads * 0.6),
            ..Ground::default()
        }
    }
}

/// Impact craters on level ground. Returns the height change and the shade of
/// fresh ejecta.
fn craters(p: Vec3, density: f32, seed: u32, lod: Lod) -> (f32, f32) {
    let (mut height, mut fresh) = (0.0, 0.0_f32);
    let mut cell = 6.2_f32;
    for octave in 0..8_u32 {
        let resolved = lod.weight(8.0 / cell);
        if resolved <= 0.0 {
            break;
        }
        let (qx, qz) = (p.x / cell, p.z / cell);
        let (bx, bz) = (floor_i(qx - 0.5), floor_i(qz - 0.5));
        for corner in 0..4 {
            let (cx, cz) = (bx + (corner & 1), bz + (corner >> 1));
            let h = hash_cell(cx, 5, cz, seed.wrapping_add(octave * 977));
            let r = hash_unit3(h);
            let t = hash_unit3(h.wrapping_mul(0x5851_F42D) ^ (h >> 7));
            if t.x > density {
                continue;
            }
            let (dx, dz) = (
                qx - cx as f32 - 0.25 - r.x * 0.5,
                qz - cz as f32 - 0.25 - r.y * 0.5,
            );
            let radius = 0.05 + 0.17 * t.y * t.y;
            let wobble = 1.0 + noise(p * (2.4 / (cell * radius)), seed ^ 0x3) * 0.07;
            let d = (dx * dx + dz * dz).sqrt() / radius * wobble;
            if d > 2.4 {
                continue;
            }
            let bowl = if d < 1.0 {
                (d * d - 1.0).max(-0.74)
            } else {
                0.0
            };
            let lip = (d - 1.0) / if d < 1.0 { 0.15 } else { 0.42 };
            let rim = exp_fast(-lip * lip) * 0.30 * smoothstep(2.4, 1.6, d);
            let age = t.z;
            let depth = radius * cell * (0.36 - 0.27 * age) * resolved;
            height += depth * (bowl + rim);
            fresh = fresh.max(smoothstep(2.2, 0.9, d) * (1.0 - age * 1.6).max(0.0));
        }
        cell *= 0.47;
    }
    (height, fresh)
}

/// Scattered stones: height and the random shade of the stone.
fn stones(p: Vec3, cell: f32, size: f32, density: f32, seed: u32) -> (f32, f32) {
    let (qx, qz) = (p.x / cell, p.z / cell);
    let (cx, cz) = (floor_i(qx), floor_i(qz));
    let h = hash_cell(cx, 13, cz, seed);
    let r = hash_unit3(h);
    let t = hash_unit3(h.wrapping_mul(0x5851_F42D) ^ (h >> 7));
    // Stones lie in fields, with bare ground between.
    let field = clamp01(0.45 + noise(p * 0.9, seed ^ 0x1) * 0.9);
    if t.x > density * field {
        return (0.0, 0.0);
    }
    // Many small ones, few large.
    let radius = size * (0.18 + 0.82 * t.y * t.y * t.y);
    let (dx, dz) = (
        (qx - cx as f32 - 0.2 - r.x * 0.6) * cell / radius,
        (qz - cz as f32 - 0.2 - r.y * 0.6) * cell / radius,
    );
    let (sine, cosine) = (t.z * std::f32::consts::PI).sin_cos_det();
    let (a, b) = (
        dx * cosine + dz * sine,
        (dz * cosine - dx * sine) * (1.0 + 0.6 * r.z),
    );
    let bump = noise(p * (1.1 / radius), seed ^ 0x2) * 0.30;
    let d2 = (a * a + b * b) * (1.0 + bump);
    if d2 >= 1.0 {
        return (0.0, 0.0);
    }
    // Broken blocks: a few flat faces, sunk into the ground.
    let face = 0.62 + 0.30 * r.y - (a * (0.35 + 0.4 * r.x)) - b * (r.y - 0.5) * 0.5;
    let other = 0.75 + b * 0.55 + a * 0.20;
    let body = (1.0 - d2) * (1.0 + d2 * 0.6);
    let rise = body.min(face).min(other).max(0.0);
    (rise * radius * (0.7 + 0.5 * r.z), t.z)
}

/// Irregular slabs: distance to the nearest joint, and a random value for the
/// slab. Looks far enough around for the distance never to jump.
fn floes(x: f32, z: f32, seed: u32) -> (f32, f32) {
    let (bx, bz) = (floor_i(x), floor_i(z));
    let site = |cx: i32, cz: i32| {
        let h = hash_cell(cx, 3, cz, seed);
        let r = hash_unit3(h);
        (
            cx as f32 + 0.1 + r.x * 0.8 - x,
            cz as f32 + 0.1 + r.y * 0.8 - z,
            r.z,
        )
    };
    let mut nearest = (f32::MAX, 0.0, 0.0, 0.0);
    for cz in bz - 1..=bz + 1 {
        for cx in bx - 1..=bx + 1 {
            let (dx, dz, tone) = site(cx, cz);
            let d2 = dx * dx + dz * dz;
            if d2 < nearest.0 {
                nearest = (d2, dx, dz, tone);
            }
        }
    }
    let (_, nx, nz, tone) = nearest;
    let mut edge = f32::MAX;
    for cz in bz - 2..=bz + 2 {
        for cx in bx - 2..=bx + 2 {
            let (dx, dz, _) = site(cx, cz);
            let (ex, ez) = (dx - nx, dz - nz);
            let apart = (ex * ex + ez * ez).sqrt();
            if apart > 1e-4 {
                edge = edge.min(((dx + nx) * ex + (dz + nz) * ez) * 0.5 / apart);
            }
        }
    }
    (edge.max(0.0), tone)
}
