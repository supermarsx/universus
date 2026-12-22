//! Frozen worlds: fractured shells, pressure ridges, glaciers and blue ice.

use super::super::atmosphere::AtmosphereModel;
use super::super::clouds::CloudStyle;
use super::super::det::Det;
use super::super::features::{craters, plates};
use super::super::noise::{eroded_fbm, fbm, noise, ridged, warp, Lod};
use super::super::Rolls;
use super::{hex, GlobeSpec, Material, Relief, SurfaceModel, Tints};
use crate::math::{clamp01, smoothstep, Vec3};
use crate::PlanetVisualProfile;

struct Ice {
    seed: u32,
    offset: Vec3,
    plate_frequency: f32,
    fractures: f32,
    highlands: f32,
    snow: Vec3,
    pale: Vec3,
    blue: Vec3,
    crack: Vec3,
    rock: Vec3,
}

pub(super) fn spec(profile: &PlanetVisualProfile) -> GlobeSpec {
    let mut rolls = Rolls::new(profile.seed, 0x1CE0);
    let key = profile.archetype_key.as_str();
    let has = |part: &str| key.contains(part);
    let palettes = [
        // Snow, pale ice, deep ice, fracture fill, bare rock.
        (0xEEF3F7, 0xC4D6E2, 0x6C9CBA, 0x2C5474, 0x5A606C),
        (0xEEF2F6, 0xC4D4E2, 0x6A90B8, 0x2C4A78, 0x545866),
        (0xF0F4F4, 0xC2D8DA, 0x6CA0A8, 0x2C5C68, 0x586468),
        // Salts from a buried ocean stain the fractures brown.
        (0xF2EEE6, 0xD0D4D6, 0x84A2B4, 0x8A5438, 0x6A5E58),
    ];
    let choice = if has("europa") {
        3
    } else if has("rogue") {
        1
    } else {
        rolls.pick(palettes.len())
    };
    let (snow, pale, blue, crack, rock) = palettes[choice];
    let dim = if has("rogue") { 0.50 } else { 1.0 };
    let shell = has("shell") || has("europa") || has("enceladus");
    let surface = Ice {
        seed: profile.seed as u32 ^ (profile.seed >> 32) as u32,
        offset: rolls.offset(),
        plate_frequency: rolls.range(1.7, 2.6),
        fractures: if shell { 1.0 } else { rolls.range(0.55, 0.9) },
        highlands: if shell { 0.25 } else { rolls.range(0.7, 1.0) },
        snow: hex(snow) * dim,
        pale: hex(pale) * dim,
        blue: hex(blue) * dim,
        crack: hex(crack) * dim,
        rock: hex(rock) * dim,
    };
    let density = profile.atmosphere_density.clamp(0.18, 0.7);
    GlobeSpec {
        surface: Box::new(surface),
        air: AtmosphereModel {
            rayleigh: Vec3::new(2.0, 4.6, 8.4) * density,
            mie: Vec3::new(1.5, 1.8, 2.1) * density,
            mie_absorption: Vec3::splat(0.1),
            scale_height: 0.0115,
            haze_height: 0.006,
            anisotropy: 0.70,
        },
        clouds: CloudStyle {
            coverage: (profile.cloud_density * 0.6).clamp(0.05, 0.22),
            opacity: 0.70,
            colour: Vec3::new(0.93, 0.96, 1.0),
            storms: 3,
            storm_size: 0.34,
            streak: 2.0,
            frequency: 2.0,
        },
        relief_scale: 0.040,
        exposure: 0.80,
        saturation: 1.05,
        regolith: 0.15,
        land_in_view: None,
        solid: true,
        veiled: false,
        lit_nights: false,
        tints: Tints {
            snow: hex(snow) * dim,
            deep: hex(crack) * dim,
            shelf: hex(blue) * dim,
            ..Tints::bare(
                hex(pale) * dim,
                hex(snow) * dim,
                hex(blue) * dim,
                hex(rock) * dim,
                hex(crack) * dim,
            )
        },
    }
}

impl SurfaceModel for Ice {
    fn relief(&self, p: Vec3, lod: Lod) -> Relief {
        let s = self.seed;
        let base = p + self.offset;
        let bend = warp(base, 1.8, 4, s ^ 0x01, lod);
        let q = base + bend * 0.16;
        let region = fbm(q, 1.3, 5, 0.52, s ^ 0x02, lod);

        // Three generations of fractures, each finer and shallower.
        let mut groove = 0.0_f32;
        let mut ridge = 0.0_f32;
        let mut shade = 0.5;
        let fine = warp(base, 9.0, 3, s ^ 0x03, lod) * 0.022;
        for level in 0..3_u32 {
            let scale = self.plate_frequency * [1.0, 2.7, 7.4][level as usize];
            let (edge, tone) = plates((q + fine) * scale, s ^ (0x40 + level));
            let width = [0.030, 0.034, 0.045][level as usize];
            let present = smoothstep(
                -0.35,
                0.25,
                noise(base * (1.4 + level as f32), s ^ (0x50 + level)),
            );
            let strength = present * [1.0, 0.75, 0.50][level as usize] * lod.weight(scale * 3.0);
            groove = groove.max(smoothstep(width, width * 0.2, edge) * strength);
            let shoulder = (edge - width * 1.9) / width;
            ridge = ridge.max((-shoulder * shoulder).exp_det() * strength);
            if level == 0 {
                shade = tone;
            }
        }
        let (hills, _) = eroded_fbm(q, 4.5, 9, 0.53, s ^ 0x04, lod);
        let crests = ridged(q, 5.0, 7, 0.52, s ^ 0x05, lod);
        let peaks = smoothstep(0.02, 0.45, region) * self.highlands;
        let pits = craters(p, 2.0, 7, 0.17, s ^ 0x06, lod);
        let height = region * 0.14
            + hills * 0.075
            + peaks * crests * 0.62
            + (ridge * 0.075 - groove * 0.115) * self.fractures * (1.0 - peaks * 0.5)
            + pits.height * 3.8;
        Relief {
            height,
            channels: [region, groove * self.fractures, shade, crests * peaks],
        }
    }

    fn material(&self, p: Vec3, relief: &Relief, slope: f32, lod: Lod) -> Material {
        let s = self.seed;
        let base = p + self.offset;
        let [region, groove, shade, peaks] = relief.channels;
        let drift = fbm(base, 3.0, 6, 0.58, s ^ 0x20, lod);
        let grain = fbm(base, 27.0, 5, 0.62, s ^ 0x21, lod);
        // Old ice is blue and bare; young snow lies over the rest.
        let bare = clamp01(0.40 - region * 0.85 + drift * 0.75 + (shade - 0.5) * 0.45);
        let mut ground = self.snow.lerp(self.pale, smoothstep(0.02, 0.45, bare));
        ground = ground.lerp(self.blue, smoothstep(0.38, 0.92, bare) * 0.78);
        let latitude = p.y.abs();
        ground = ground.lerp(
            self.snow,
            smoothstep(0.62, 0.95, latitude + drift * 0.12) * 0.8,
        );
        ground = ground.lerp(self.crack, groove * 0.80);
        let cliff = smoothstep(0.42, 0.95, slope + grain * 0.10) * smoothstep(0.12, 0.4, peaks);
        ground = ground.lerp(self.rock, cliff * 0.72);
        ground = ground.lerp(self.blue, smoothstep(0.22, 0.8, slope) * 0.22);
        Material::matte(ground * (1.0 + grain * 0.09 + drift * 0.06))
    }
}
