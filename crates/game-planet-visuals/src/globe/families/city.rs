//! Built worlds: a city over every continent, or a shell of machinery.

use super::super::atmosphere::AtmosphereModel;
use super::super::clouds::CloudStyle;
use super::super::features::{hull, towns};
use super::super::noise::{fbm, floor_i, hash_cell, hash_unit3, noise, ridged, warp, Lod};
use super::super::{quantile_on_sphere, Rolls};
use super::{hex, GlobeSpec, Material, Relief, SurfaceModel, Tints};
use crate::math::{clamp01, smoothstep, Vec3};
use crate::PlanetVisualProfile;

/// A capital. The street grid of the land around it is laid out from here.
struct Hub {
    centre: Vec3,
    east: Vec3,
    north: Vec3,
    radius: f32,
}

struct City {
    seed: u32,
    offset: Vec3,
    sea_level: f32,
    machine: bool,
    hubs: Vec<Hub>,
    /// Trunk roads between neighbouring hubs.
    roads: Vec<(Vec3, Vec3)>,
    roof: Vec3,
    street: Vec3,
    copper: Vec3,
    park: Vec3,
    sea: Vec3,
    lamp: Vec3,
}

pub(super) fn spec(profile: &PlanetVisualProfile) -> GlobeSpec {
    let mut rolls = Rolls::new(profile.seed, 0xC174);
    let machine = profile.archetype_key.contains("artificial");
    let palettes = [
        // Roofs, streets, copper, parks, sea, lamps.
        (0x8E8A84, 0x4A4644, 0x9A6E4C, 0x47583E, 0x122C42, 0xFFB45C),
        (0x868E98, 0x40464E, 0x7E7468, 0x3E5648, 0x0E2E4C, 0xFFC47C),
        (0x9A8C7C, 0x4E443E, 0xA87C50, 0x5A5C3A, 0x1A3440, 0xFFA850),
    ];
    let shells = [
        (0x767E88, 0x2A2E36, 0x8C7A5C, 0x4E5A66, 0x14181E, 0x58D0FF),
        (0x82807C, 0x2C2A2C, 0x9C5C3C, 0x565050, 0x181414, 0xFF8840),
        (0x6E7C7C, 0x242C2E, 0x647C74, 0x485854, 0x101A1C, 0x60FFC8),
    ];
    let (roof, street, copper, park, sea, lamp) = if machine {
        shells[rolls.pick(shells.len())]
    } else {
        palettes[rolls.pick(palettes.len())]
    };
    let mut hubs = Vec::new();
    for _ in 0..34 {
        let y = rolls.range(-0.88, 0.88);
        let (sine, cosine) =
            super::super::det::Det::sin_cos_det(rolls.range(0.0, std::f32::consts::TAU));
        let ring = (1.0 - y * y).sqrt();
        let centre = Vec3::new(ring * cosine, y, ring * sine);
        let east = Vec3::new(centre.z, 0.0, -centre.x).normalize();
        hubs.push(Hub {
            centre,
            east,
            north: centre.cross(east),
            radius: rolls.range(0.05, 0.16),
        });
    }
    let mut roads = Vec::new();
    for (i, from) in hubs.iter().enumerate() {
        for to in &hubs[i + 1..] {
            if (from.centre - to.centre).length() < 0.80 {
                roads.push((from.centre, to.centre));
            }
        }
    }
    let mut surface = City {
        seed: profile.seed as u32 ^ (profile.seed >> 32) as u32,
        offset: rolls.offset(),
        sea_level: 0.0,
        machine,
        hubs,
        roads,
        roof: hex(roof),
        street: hex(street),
        copper: hex(copper),
        park: hex(park),
        sea: hex(sea),
        lamp: hex(lamp),
    };
    let lod = Lod {
        max_frequency: 24.0,
    };
    let share = if machine {
        0.10
    } else {
        rolls.range(0.14, 0.34)
    };
    surface.sea_level = quantile_on_sphere(share, |p| surface.basins(p, lod));
    GlobeSpec {
        surface: Box::new(surface),
        air: AtmosphereModel {
            rayleigh: Vec3::new(2.1, 4.6, 9.4) * if machine { 0.30 } else { 0.58 },
            mie: Vec3::new(2.4, 2.1, 1.8) * if machine { 0.5 } else { 1.1 },
            mie_absorption: Vec3::new(0.2, 0.4, 0.6),
            scale_height: 0.0125,
            haze_height: 0.0065,
            anisotropy: 0.70,
        },
        clouds: CloudStyle {
            coverage: if machine { 0.05 } else { 0.17 },
            opacity: 0.86,
            colour: Vec3::new(0.90, 0.91, 0.94),
            storms: 3,
            storm_size: 0.36,
            streak: 1.6,
            frequency: 2.1,
        },
        relief_scale: 0.030,
        exposure: 0.98,
        saturation: 1.10,
        regolith: 0.0,
        land_in_view: None,
        solid: true,
        veiled: false,
        lit_nights: true,
        tints: Tints {
            deep: hex(sea),
            plant: hex(park),
            grass: hex(park) * 1.3,
            ..Tints::bare(
                hex(roof),
                hex(roof) * 1.3,
                hex(street),
                hex(roof) * 0.8,
                hex(lamp),
            )
        },
    }
}

/// Blocks of uneven size on a street grid: distance to the nearest street, in
/// blocks, and a random value for each block.
fn quarters((x, z): (f32, f32), rows: f32, seed: u32) -> (f32, f32) {
    let (x, z) = (x * rows, z * rows);
    let (row, across) = split(z, hash_cell(3, 0, 0, seed));
    // Blocks of neighbouring rows are offset, so few streets run on for ever.
    let shift = hash_unit3(hash_cell(row, 1, 0, seed)).x;
    let (column, along) = split(x * 0.7 + shift, hash_cell(row / 3, 2, 0, seed));
    let value = hash_unit3(hash_cell(column, 4, row, seed)).y;
    (across.min(along), value)
}

/// Cuts a line into pieces of varied length. Returns the piece and the
/// distance to its nearer end.
fn split(at: f32, seed: u32) -> (i32, f32) {
    let edge = |i: i32| i as f32 + hash_unit3(hash_cell(i, 7, 0, seed)).x * 0.6;
    let mut piece = floor_i(at);
    if at < edge(piece) {
        piece -= 1;
    }
    (piece, (at - edge(piece)).min(edge(piece + 1) - at))
}

impl City {
    fn basins(&self, p: Vec3, lod: Lod) -> f32 {
        let base = p + self.offset;
        let q = base + warp(base, 1.5, 3, self.seed ^ 0x01, lod) * 0.22;
        fbm(q, 1.3, 7, 0.52, self.seed ^ 0x02, lod)
    }
}

impl SurfaceModel for City {
    fn relief(&self, p: Vec3, lod: Lod) -> Relief {
        let s = self.seed;
        let above = self.basins(p, lod) - self.sea_level;
        if above <= 0.0 && !self.machine {
            return Relief {
                height: 0.0,
                channels: [above, 0.0, 0.0, 0.0],
            };
        }
        let base = p + self.offset;
        let (mut roofs, mut streets, mut tone) = (0.0, 0.0_f32, 0.0);
        if self.machine {
            (streets, roofs, tone) = hull(p, s ^ 0x40, lod);
        } else {
            let wander = base * 3.0;
            let bend = Vec3::new(
                noise(wander, s ^ 0x51),
                noise(wander, s ^ 0x52),
                noise(wander, s ^ 0x53),
            );
            let site = p + bend * 0.10;
            let nearest = self
                .hubs
                .iter()
                .max_by(|a, b| site.dot(a.centre).total_cmp(&site.dot(b.centre)));
            if let Some(hub) = nearest {
                let local = (site.dot(hub.east), site.dot(hub.north));
                for (level, rows) in [11.0_f32, 34.0, 96.0].into_iter().enumerate() {
                    let resolved = lod.weight(rows * 1.3);
                    if resolved <= 0.0 {
                        break;
                    }
                    let (edge, value) = quarters(local, rows, s ^ (0x40 + level as u32));
                    let width = [0.035, 0.06, 0.10][level];
                    let share = [0.42, 0.50, 0.55][level] * resolved;
                    streets = streets.max(smoothstep(width, width * 0.3, edge) * share);
                    roofs += (value - 0.5) * [0.45, 0.62, 0.70][level] * share;
                    tone += (value - 0.5) * [0.60, 0.75, 0.80][level] * share;
                }
            }
            for (from, to) in &self.roads {
                // Distance to the great circle, within the stretch between.
                let side = from.cross(*to).normalize();
                let off = p.dot(side).abs();
                if off < 0.012 && p.dot(*from).min(p.dot(*to)) > from.dot(*to) {
                    let width = (1.4 / lod.max_frequency).max(0.0035);
                    let strength = (0.0035 / width).max(0.25);
                    streets = streets.max(smoothstep(width, width * 0.3, off) * strength);
                }
            }
        }
        // The towers of the capitals stand over the rest.
        let mut hub = 0.0_f32;
        for capital in &self.hubs {
            let d = (p - capital.centre).length() / capital.radius;
            if d < 1.0 {
                hub = hub.max((1.0 - d) * (1.0 - d * 0.4));
            }
        }
        let height =
            0.12 + roofs * 0.22 + hub * 0.34 - streets * if self.machine { 0.10 } else { 0.05 };
        Relief {
            height,
            channels: [above, streets, tone, hub],
        }
    }

    fn material(&self, p: Vec3, relief: &Relief, slope: f32, lod: Lod) -> Material {
        let s = self.seed;
        let base = p + self.offset;
        let [above, streets, tone, hub] = relief.channels;
        let grain = fbm(base, 40.0, 4, 0.7, s ^ 0x20, lod);
        if above <= 0.0 && !self.machine {
            let shelf = smoothstep(-0.05, 0.0, above);
            let sea = self.sea.lerp(hex(0x2E6474), shelf * 0.7);
            return Material {
                water: 1.0,
                ..Material::matte(sea)
            };
        }
        let regions = fbm(base, 2.2, 6, 0.56, s ^ 0x21, lod);
        let mut ground = self.roof * (0.86 + tone * 0.75);
        ground = ground.lerp(
            self.copper,
            smoothstep(0.05, 0.6, regions + tone * 0.5) * if self.machine { 0.28 } else { 0.60 },
        );
        let green =
            smoothstep(0.10, 0.50, -regions + tone * 0.7) * if self.machine { 0.35 } else { 0.75 };
        ground = ground.lerp(self.park, green);
        if self.machine {
            // Open bays show the dark works below the shell.
            ground = ground.lerp(self.sea, smoothstep(0.02, -0.02, above) * 0.85);
        }
        ground = ground.lerp(
            self.street,
            streets * if self.machine { 0.85 } else { 0.45 },
        );
        ground = ground.lerp(self.roof * 1.25, hub * 0.5);
        ground = ground * (1.0 + grain * 0.22 - clamp01(slope) * 0.10);

        let busy = clamp01(0.42 + regions * 0.7 + hub * 1.2 - green * 0.6);
        let points = towns(base, 0.35 + busy * 0.6, s ^ 0x31, lod);
        // Streets fade out of sight between the districts.
        let district = smoothstep(-0.30, 0.45, regions + noise(base * 5.0, s ^ 0x34) * 0.35);
        let lanes = streets
            * (0.35 + busy)
            * if self.machine {
                1.0
            } else {
                0.25 + district * 0.55
            };
        let flicker = 0.7 + 0.6 * ridged(base, 9.0, 3, 0.5, s ^ 0x32, lod);
        let light = busy * busy * 0.10 + points * busy * 1.0 + lanes * 0.55 * flicker;
        let lights = self.lamp * (light * (0.85 + noise(base * 6.0, s ^ 0x33) * 0.3));
        Material {
            lights,
            glow: if self.machine {
                self.lamp * (streets * streets * 0.10 * busy)
            } else {
                Vec3::ZERO
            },
            ..Material::matte(ground)
        }
    }
}
