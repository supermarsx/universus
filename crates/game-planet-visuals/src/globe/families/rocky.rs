//! Airless worlds: impact basins, dark lava plains and dusty highlands.

use super::super::atmosphere::AtmosphereModel;
use super::super::clouds::CloudStyle;
use super::super::features::{craters, ray_craters, rays, RayCrater};
use super::super::noise::{eroded_fbm, fbm, ridged, warp, Lod};
use super::super::{quantile_on_sphere, Rolls};
use super::{hex, GlobeSpec, Material, Relief, SurfaceModel, Tints};
use crate::math::{clamp01, smoothstep, Vec3};
use crate::PlanetVisualProfile;

struct Rocky {
    seed: u32,
    offset: Vec3,
    plain_level: f32,
    crater_density: f32,
    young: Vec<RayCrater>,
    /// How much darker the lava plains are than the highlands.
    contrast: f32,
    ridges: f32,
    highland: Vec3,
    dust: Vec3,
    plain: Vec3,
    stain: Vec3,
}

pub(super) fn spec(profile: &PlanetVisualProfile) -> GlobeSpec {
    build(profile, false)
}

/// Small companions: paler, more battered, with wide grey seas.
pub(super) fn moon(profile: &PlanetVisualProfile) -> GlobeSpec {
    build(profile, true)
}

fn build(profile: &PlanetVisualProfile, moon: bool) -> GlobeSpec {
    let mut rolls = Rolls::new(profile.seed, 0x40C4);
    let key = profile.archetype_key.as_str();
    // Highland, dust, plain, mineral stain.
    let moons = [
        (0x9C9A96, 0xC6C3BC, 0x4C4C50, 0x857C70),
        (0x8E9298, 0xBABEC4, 0x42464E, 0x747880),
        (0xA0968C, 0xCAC0B2, 0x544C46, 0x8E7460),
        (0x86807C, 0xB2ACA4, 0x3E3A3A, 0x7E6A58),
    ];
    let greys = [
        (0xA89F92, 0xC9BDAA, 0x4C4744, 0x8C6A4C),
        (0x9A948E, 0xBEB8B0, 0x3F3F44, 0x7A7066),
        (0xB09A7E, 0xD2BC98, 0x57473A, 0x9A5E36),
    ];
    let irons = [
        (0x825846, 0xAA8268, 0x342828, 0x94462C),
        (0x8A7062, 0xB89C88, 0x352C2E, 0xA04E30),
    ];
    let basalts = [
        (0x766E68, 0xA09282, 0x2C2A2C, 0x965232),
        (0x6C7074, 0x989A98, 0x262A30, 0x806048),
        (0x84705E, 0xAC9478, 0x322A26, 0xA45A30),
    ];
    let (highland, dust, plain, stain) = if moon {
        moons[rolls.pick(moons.len())]
    } else if key.contains("iron") || key.contains("chthonian") {
        irons[rolls.pick(irons.len())]
    } else if key.contains("basalt") || key.contains("proto") {
        basalts[rolls.pick(basalts.len())]
    } else {
        greys[rolls.pick(greys.len())]
    };
    let mut surface = Rocky {
        seed: profile.seed as u32 ^ (profile.seed >> 32) as u32,
        offset: rolls.offset(),
        plain_level: 0.0,
        crater_density: rolls.range(0.45, 0.95),
        young: Vec::new(),
        contrast: rolls.range(0.62, 1.0),
        ridges: rolls.range(0.5, 1.0),
        highland: hex(highland),
        dust: hex(dust),
        plain: hex(plain),
        stain: hex(stain),
    };
    let count = 2 + rolls.pick(6);
    surface.young = ray_craters(&mut rolls, count);
    let plains = if moon {
        rolls.range(0.10, 0.44)
    } else {
        rolls.range(0.08, 0.42)
    };
    let lod = Lod {
        max_frequency: 24.0,
    };
    surface.plain_level = quantile_on_sphere(plains, |p| surface.basins(p, lod).0);
    GlobeSpec {
        surface: Box::new(surface),
        air: AtmosphereModel::NONE,
        clouds: CloudStyle::NONE,
        relief_scale: 0.052,
        exposure: 0.80,
        saturation: 1.10,
        regolith: 0.65,
        land_in_view: None,
        solid: true,
        veiled: false,
        lit_nights: false,
        tints: Tints::bare(
            hex(highland),
            hex(dust),
            hex(plain),
            hex(highland) * 0.8,
            hex(stain),
        ),
    }
}

impl Rocky {
    fn basins(&self, p: Vec3, lod: Lod) -> (f32, Vec3) {
        let base = p + self.offset;
        let q = base
            + warp(base, 1.6, 3, self.seed ^ 0x01, lod) * 0.20
            + warp(base, 6.0, 3, self.seed ^ 0x08, lod) * 0.022;
        // Giant impacts dug the round seas that lava filled later.
        let impacts = craters(p, 0.9, 3, 0.80, self.seed ^ 0x09, lod);
        let level = fbm(q, 1.35, 6, 0.50, self.seed ^ 0x02, lod) * 0.75 + impacts.height * 5.0;
        (level, q)
    }
}

impl SurfaceModel for Rocky {
    fn relief(&self, p: Vec3, lod: Lod) -> Relief {
        let s = self.seed;
        let (basin, q) = self.basins(p, lod);
        let shore = fbm(q, 7.5, 6, 0.60, s ^ 0x07, lod);
        let old = craters(p, 1.25, 9, self.crater_density, s ^ 0x05, lod);
        // Lava pools in the low ground and in the craters that open onto it.
        // Rims that stand above the flood survive as rings and headlands.
        let ground = basin - self.plain_level + shore * 0.10;
        let above = ground + old.height * 5.5;
        let flooded = smoothstep(0.030, -0.030, above);
        // Thin lava and dust blur the border far beyond the shore itself.
        let tone = smoothstep(0.26, -0.18, above + shore * 0.16 + basin * 0.05);
        let (hills, _) = eroded_fbm(p + self.offset, 5.0, 9, 0.55, s ^ 0x03, lod);
        let crests = ridged(q, 3.6, 6, 0.5, s ^ 0x04, lod) * self.ridges;
        let young = craters(p, 2.6, 7, 0.26, s ^ 0x06, lod);
        let (dig, streaks) = rays(p, &self.young, s ^ 0x0A, lod);
        // Foothills sink gently under the lava instead of ending in a cliff.
        let rough = 0.06 + 0.94 * smoothstep(-0.02, 0.24, above);
        let rise = ground.max(0.0);
        let height = (rise * 1.16 / (1.0 + rise * 2.4)) * (1.0 - flooded)
            + hills * 0.140 * rough
            + crests * 0.12 * rough
            + old.height * (6.4 * (1.0 - flooded) + 0.30 * flooded)
            + young.height * 6.0
            + dig * 8.0;
        Relief {
            height,
            channels: [
                tone * 0.66 + flooded * 0.34,
                old.floor * rough,
                streaks.max(old.ejecta.max(young.ejecta) * 0.75),
                hills,
            ],
        }
    }

    fn material(&self, p: Vec3, relief: &Relief, slope: f32, lod: Lod) -> Material {
        let s = self.seed;
        let base = p + self.offset;
        let [flooded, floor, ejecta, hills] = relief.channels;
        let regions = fbm(base, 1.9, 5, 0.58, s ^ 0x20, lod);
        let grain = fbm(base, 30.0, 5, 0.66, s ^ 0x21, lod);
        let mut ground = self
            .highland
            .lerp(self.dust, clamp01(0.30 + hills * 0.70 + regions * 0.45));
        ground = ground.lerp(self.stain, smoothstep(0.05, 0.80, regions) * 0.34);
        ground = ground.lerp(self.highland * 0.70, floor * 0.55);
        // Several floods of different age and tint cover one another.
        let floods = fbm(base, 3.7, 6, 0.55, s ^ 0x23, lod);
        let plain = self.plain * (1.0 + regions * 0.35 + floods * 0.45)
            + self.stain * (clamp01(floods) * 0.16);
        ground = ground.lerp(plain, flooded * 0.86 * self.contrast);
        // Fresh slopes shed their dark, weathered skin.
        ground = ground.lerp(self.dust * 1.15, smoothstep(0.30, 0.95, slope) * 0.30);
        ground = ground.lerp(self.dust * 1.45, ejecta * 0.72);
        Material::matte(ground * (1.0 + grain * 0.30))
    }
}
