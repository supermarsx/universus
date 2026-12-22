//! Worlds shaped by heat: cooling lava crust, ash volcanoes, sulfur plains.

use super::super::atmosphere::AtmosphereModel;
use super::super::clouds::CloudStyle;
use super::super::det::Det;
use super::super::features::{craters, plates};
use super::super::noise::{eroded_fbm, fbm, noise, ridged, warp, Lod};
use super::super::{quantile_on_sphere, Rolls};
use super::{hex, GlobeSpec, Material, Relief, SurfaceModel, Tints};
use crate::math::{clamp01, smoothstep, Vec3};
use crate::PlanetVisualProfile;

struct Lava {
    seed: u32,
    offset: Vec3,
    sea_level: f32,
    crack_frequency: f32,
    /// How much of the crust is still split open.
    open: f32,
    crust: Vec3,
    ash: Vec3,
    rock: Vec3,
    hot: Vec3,
    white_hot: Vec3,
}

pub(super) fn lava(profile: &PlanetVisualProfile) -> GlobeSpec {
    let mut rolls = Rolls::new(profile.seed, 0x1A7A);
    let molten = profile.archetype_key.contains("lava-magma");
    let palettes = [
        // Crust, ash, bare rock, glow, hottest glow.
        (0x1E1A1C, 0x4A4240, 0x5C4438, 0xFF4210, 0xFFB040),
        (0x242024, 0x58504E, 0x6E4A3A, 0xFF3408, 0xFF9428),
        (0x1A1C22, 0x444850, 0x504A4C, 0xFF5214, 0xFFC860),
        (0x2A1E1A, 0x6A5444, 0x7C4C30, 0xF83A0C, 0xFFA838),
    ];
    let (crust, ash, rock, hot, white_hot) = palettes[rolls.pick(palettes.len())];
    let mut surface = Lava {
        seed: profile.seed as u32 ^ (profile.seed >> 32) as u32,
        offset: rolls.offset(),
        sea_level: 0.0,
        crack_frequency: rolls.range(2.6, 4.4),
        open: if molten {
            rolls.range(0.8, 1.0)
        } else {
            rolls.range(0.35, 0.65)
        },
        crust: hex(crust),
        ash: hex(ash),
        rock: hex(rock),
        hot: hex(hot),
        white_hot: hex(white_hot),
    };
    let share = if molten {
        rolls.range(0.16, 0.34)
    } else {
        rolls.range(0.03, 0.09)
    };
    let lod = Lod {
        max_frequency: 24.0,
    };
    surface.sea_level = quantile_on_sphere(share, |p| surface.basins(p, lod).0);
    let smoke = if molten { 0.10 } else { 0.20 };
    GlobeSpec {
        surface: Box::new(surface),
        air: AtmosphereModel {
            rayleigh: Vec3::new(0.5, 0.45, 0.5),
            mie: Vec3::new(4.2, 2.0, 1.1) * if molten { 0.9 } else { 0.7 },
            mie_absorption: Vec3::new(0.3, 1.0, 1.5),
            scale_height: 0.011,
            haze_height: 0.0085,
            anisotropy: 0.60,
        },
        clouds: CloudStyle {
            coverage: smoke,
            opacity: 0.62,
            colour: Vec3::new(0.34, 0.29, 0.27),
            storms: 2,
            storm_size: 0.30,
            streak: 1.8,
            frequency: 2.2,
        },
        relief_scale: 0.046,
        exposure: 1.10,
        saturation: 1.08,
        regolith: 0.2,
        land_in_view: None,
        solid: true,
        veiled: false,
        lit_nights: false,
        tints: Tints::bare(hex(ash), hex(ash) * 1.5, hex(crust), hex(rock), hex(hot)),
    }
}

impl Lava {
    fn basins(&self, p: Vec3, lod: Lod) -> (f32, Vec3) {
        let base = p + self.offset;
        let q = base + warp(base, 1.7, 4, self.seed ^ 0x01, lod) * 0.22;
        (fbm(q, 1.7, 8, 0.52, self.seed ^ 0x02, lod), q)
    }
}

impl SurfaceModel for Lava {
    fn relief(&self, p: Vec3, lod: Lod) -> Relief {
        let s = self.seed;
        let (basin, q) = self.basins(p, lod);
        let above = basin - self.sea_level;
        let shore = smoothstep(-0.012, 0.030, above);
        let (hills, _) = eroded_fbm(q, 4.4, 9, 0.55, s ^ 0x03, lod);
        let crests = ridged(q, 4.6, 7, 0.52, s ^ 0x04, lod);
        // Rifts follow plate edges; heat fades away from the hot provinces.
        let bend = warp(q, 7.0, 4, s ^ 0x05, lod) * 0.030;
        let province = fbm(q, 1.1, 3, 0.5, s ^ 0x06, lod);
        let warm = smoothstep(
            0.30 - self.open * 0.62,
            0.62 - self.open * 0.35,
            province - above * 0.35,
        );
        let mut rift = 0.0_f32;
        let mut halo = 0.0_f32;
        for level in 0..3_u32 {
            let scale = self.crack_frequency * [1.0, 2.5, 6.1][level as usize];
            let resolved = lod.weight(scale * 2.0);
            if resolved <= 0.0 {
                break;
            }
            let (edge, tone) = plates((q + bend) * scale, s ^ (0x40 + level));
            let width = [0.030, 0.034, 0.040][level as usize] * (0.35 + warm);
            let wake =
                [1.0, 0.75, 0.50][level as usize] * warm * smoothstep(0.05, 0.5, tone + warm * 0.4);
            rift = rift.max(smoothstep(width, width * 0.15, edge) * wake * resolved);
            halo = halo.max(smoothstep(width * 6.0, 0.0, edge) * wake * resolved);
        }
        let pits = craters(p, 2.1, 6, 0.22, s ^ 0x07, lod);
        let height = above.max(0.0) * 0.42
            + shore * (hills * 0.13 + crests * 0.20 * smoothstep(0.05, 0.45, above))
            + pits.height * 4.0 * shore
            - rift * 0.07 * shore;
        Relief {
            height,
            channels: [above, rift, halo, warm],
        }
    }

    fn material(&self, p: Vec3, relief: &Relief, slope: f32, lod: Lod) -> Material {
        let s = self.seed;
        let base = p + self.offset;
        let [above, rift, halo, warm] = relief.channels;
        let grain = fbm(base, 26.0, 5, 0.64, s ^ 0x20, lod);
        let regions = fbm(base, 2.4, 6, 0.56, s ^ 0x21, lod);
        let mut ground = self.crust.lerp(
            self.ash,
            smoothstep(-0.10, 0.55, regions + relief.height * 0.5),
        );
        ground = ground.lerp(self.rock, smoothstep(0.25, 0.9, slope) * 0.55);
        ground = ground.lerp(self.crust * 0.7, halo * 0.6);
        ground = ground * (1.0 + grain * 0.30);

        // The lakes carry dark rafts of crust between bright, moving seams.
        let sea = smoothstep(0.012, -0.030, above);
        let mut glow = Vec3::ZERO;
        if sea > 0.0 {
            let flow = base + warp(base, 6.0, 4, s ^ 0x24, lod) * 0.10;
            let seams = 1.0 - fbm(flow, 9.0, 6, 0.60, s ^ 0x22, lod).abs() * 2.1;
            let depth = smoothstep(0.0, -0.28, above);
            // Cool provinces, so that a wide lake is not one flat glare.
            let cool = smoothstep(-0.10, 0.45, fbm(flow, 3.4, 4, 0.55, s ^ 0x25, lod));
            let heat = clamp01((seams.max(0.0) * 0.62 + depth * 0.36 + 0.06) * (1.0 - cool * 0.55));
            let fire = self.hot.lerp(self.white_hot, smoothstep(0.50, 1.0, heat));
            glow += fire * (sea * heat * heat * 1.85);
            ground = ground.lerp(self.crust * 0.6, sea);
        }
        let shoreline = smoothstep(0.050, 0.0, above) * (1.0 - sea);
        let core = rift * rift;
        let fire = self.hot.lerp(self.white_hot, core * 0.8);
        glow += fire * (rift * 1.25 + halo * halo * 0.085 + shoreline * 0.16) * (1.0 - sea);
        glow += self.hot * (warm * warm * clamp01(0.3 - regions) * 0.028);
        Material {
            glow,
            ..Material::matte(ground)
        }
    }
}

struct Volcano {
    centre: Vec3,
    radius: f32,
    red: bool,
    awake: bool,
}

struct Sulfur {
    seed: u32,
    offset: Vec3,
    volcanoes: Vec<Volcano>,
    yellow: Vec3,
    pale: Vec3,
    orange: Vec3,
    olive: Vec3,
}

/// A small world buried in sulfur by its own volcanoes.
pub(super) fn sulfur(profile: &PlanetVisualProfile) -> GlobeSpec {
    let mut rolls = Rolls::new(profile.seed, 0x5F0A);
    let palettes = [
        (0xD8BC54, 0xEEE4B4, 0xB87230, 0x7E7C44),
        (0xCEB468, 0xE8DEC0, 0xAC5C34, 0x6E7448),
        (0xDCC87C, 0xF2ECD0, 0xC48838, 0x8C8A54),
    ];
    let (yellow, pale, orange, olive) = palettes[rolls.pick(palettes.len())];
    let mut volcanoes = Vec::new();
    for index in 0..34 {
        let y = rolls.range(-0.86, 0.86);
        let (sine, cosine) = rolls.range(0.0, std::f32::consts::TAU).sin_cos_det();
        let ring = (1.0 - y * y).sqrt();
        volcanoes.push(Volcano {
            centre: Vec3::new(ring * cosine, y, ring * sine),
            radius: if index < 5 {
                rolls.range(0.040, 0.075)
            } else {
                rolls.range(0.007, 0.030)
            },
            red: index < 5 || rolls.pick(5) == 0,
            awake: rolls.pick(3) == 0,
        });
    }
    GlobeSpec {
        surface: Box::new(Sulfur {
            seed: profile.seed as u32 ^ (profile.seed >> 32) as u32,
            offset: rolls.offset(),
            volcanoes,
            yellow: hex(yellow),
            pale: hex(pale),
            orange: hex(orange),
            olive: hex(olive),
        }),
        air: AtmosphereModel::NONE,
        clouds: CloudStyle::NONE,
        relief_scale: 0.034,
        exposure: 0.74,
        saturation: 0.86,
        regolith: 0.45,
        land_in_view: None,
        solid: true,
        veiled: false,
        lit_nights: false,
        tints: Tints::bare(
            hex(yellow),
            hex(pale),
            hex(olive),
            hex(orange),
            hex(0xA03A1C),
        ),
    }
}

impl SurfaceModel for Sulfur {
    fn relief(&self, p: Vec3, lod: Lod) -> Relief {
        let s = self.seed;
        let base = p + self.offset;
        let q = base + warp(base, 2.0, 4, s ^ 0x01, lod) * 0.20;
        let (hills, _) = eroded_fbm(q, 3.6, 9, 0.52, s ^ 0x02, lod);
        let rise = noise(q * 2.3, s ^ 0x03);
        let peaks = ridged(q, 6.0, 7, 0.52, s ^ 0x04, lod) * smoothstep(0.22, 0.62, rise);
        let (mut dark, mut ring, mut heat, mut dent) = (0.0_f32, 0.0_f32, 0.0_f32, 0.0);
        let wander = fbm(base, 13.0, 5, 0.6, s ^ 0x05, lod);
        for v in &self.volcanoes {
            let offset = p - v.centre;
            let d2 = offset.dot(offset);
            let reach = v.radius * if v.red { 5.5 } else { 3.0 };
            if d2 > reach * reach {
                continue;
            }
            let d = d2.sqrt() / v.radius * (1.0 + wander * 0.55);
            let floor = smoothstep(1.0, 0.80, d);
            dent += floor * 0.10;
            dark = dark.max(floor);
            // Flows creep out unevenly from the caldera.
            let tongue = noise(
                offset * (1.0 / d2.sqrt().max(1e-4)) * 2.6 + v.centre * 9.0,
                s ^ 0x6,
            );
            dark = dark.max(smoothstep(2.7, 1.1, d - tongue * 1.8) * 0.55);
            if v.red {
                let band = (d - 3.4) / 1.0;
                ring = ring.max((-band * band).exp_det() * (0.75 + wander * 0.5));
            }
            if v.awake {
                let seam = 1.0 - (wander * 3.0 + noise(p * 60.0, s ^ 0x8)).abs();
                heat = heat.max(floor * seam.max(0.0));
            }
        }
        Relief {
            height: hills * 0.10 + peaks * 0.55 - dent,
            channels: [dark, ring, heat, peaks],
        }
    }

    fn material(&self, p: Vec3, relief: &Relief, slope: f32, lod: Lod) -> Material {
        let s = self.seed;
        let base = p + self.offset;
        let [dark, ring, heat, peaks] = relief.channels;
        let q = base + warp(base, 2.4, 4, s ^ 0x19, lod) * 0.18;
        let regions = fbm(q, 2.0, 7, 0.56, s ^ 0x20, lod);
        let frost = fbm(q, 3.3, 7, 0.58, s ^ 0x21, lod);
        let grain = fbm(base, 28.0, 5, 0.62, s ^ 0x22, lod);
        let mut ground = self
            .yellow
            .lerp(self.orange, smoothstep(-0.10, 0.70, regions) * 0.75);
        ground = ground.lerp(self.olive, smoothstep(0.0, 0.55, -regions - 0.05) * 0.60);
        ground = ground.lerp(self.pale, smoothstep(-0.12, 0.62, frost) * 0.80);
        // The poles are redder and darker, where sunlight breaks no sulfur down.
        let pole = smoothstep(0.55, 0.92, p.y.abs() + regions * 0.12);
        ground = ground.lerp(self.orange * 0.55, pole * 0.65);
        ground = ground.lerp(self.pale * 0.7, smoothstep(0.2, 0.7, peaks) * 0.4);
        ground = ground.lerp(self.orange * 0.5, smoothstep(0.4, 1.0, slope) * 0.4);
        ground = ground.lerp(hex(0xA03A1C), clamp01(ring) * 0.66);
        ground = ground.lerp(hex(0x241C18), dark * 0.92);
        Material {
            glow: hex(0xFF5A18) * (heat * 1.1),
            ..Material::matte(ground * (1.0 + grain * 0.18))
        }
    }
}
