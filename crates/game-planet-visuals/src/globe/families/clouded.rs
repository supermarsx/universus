//! Worlds under a closed cloud deck: Venus-like, acid and greenhouse skies.

use super::super::atmosphere::AtmosphereModel;
use super::super::clouds::CloudStyle;
use super::super::det::Det;
use super::super::noise::{fbm, noise, noise_d, ridged, Lod};
use super::super::Rolls;
use super::{hex, GlobeSpec, Material, Relief, SurfaceModel, Tints};
use crate::math::{clamp01, smoothstep, Vec3};
use crate::PlanetVisualProfile;

struct Clouded {
    seed: u32,
    offset: Vec3,
    /// How far the wind drags the pattern into a sideways V.
    sweep: f32,
    swirl: f32,
    texture: f32,
    light: Vec3,
    middle: Vec3,
    dark: Vec3,
    pole: Vec3,
}

pub(super) fn spec(profile: &PlanetVisualProfile) -> GlobeSpec {
    let mut rolls = Rolls::new(profile.seed, 0xC1DE);
    let key = profile.archetype_key.as_str();
    let has = |part: &str| key.contains(part);
    // Bright deck, mid tone, dark streaks, polar collar, haze.
    let creams = [
        (0xF0E2BE, 0xDDBE86, 0xA8794A, 0xE8D8B4, 0xF0D8A4),
        (0xEFDCC4, 0xD8AC82, 0x9C6448, 0xE6D2BC, 0xF0C8A0),
        (0xE8D494, 0xCFA456, 0x8E6230, 0xDCCB96, 0xE8C878),
    ];
    let acids = [
        (0xDFE0A0, 0xB0B45A, 0x6A7234, 0xD0D49C, 0xD4DC88),
        (0xE8DC8C, 0xC4A83C, 0x7C6E28, 0xD8D494, 0xE4D474),
        (0xCCDCB0, 0x92AC70, 0x56704C, 0xC4D4B0, 0xBCD49C),
    ];
    let warm = [
        (0xF2E0D0, 0xDCA488, 0xA4604C, 0xE8CCBC, 0xF0BCA0),
        (0xEADCCC, 0xCCA078, 0x865840, 0xDCC8B4, 0xE4BC94),
        (0xF0D8B0, 0xDC9C58, 0x9A5230, 0xE8CCA0, 0xF0B878),
    ];
    let dense = [
        (0xE4E8E6, 0xB4C4C4, 0x708890, 0xD8E0E0, 0xC8DCE0),
        (0xE6E0EA, 0xBCACCC, 0x7C7098, 0xD8D0E0, 0xD0C0E4),
        (0xE8E4D8, 0xC4BCA4, 0x84806C, 0xDCD8CC, 0xDCD8C0),
    ];
    let table = if has("acid") {
        acids
    } else if has("greenhouse") {
        warm
    } else if has("dense") {
        dense
    } else {
        creams
    };
    let (light, middle, dark, pole, haze) = table[rolls.pick(3)];
    let haze = hex(haze);
    GlobeSpec {
        surface: Box::new(Clouded {
            seed: profile.seed as u32 ^ (profile.seed >> 32) as u32,
            offset: rolls.offset(),
            sweep: rolls.range(0.55, 1.05) * if rolls.pick(2) == 0 { 1.0 } else { -1.0 },
            swirl: rolls.range(0.8, 1.4),
            texture: rolls.range(0.75, 1.15),
            light: hex(light),
            middle: hex(middle),
            dark: hex(dark),
            pole: hex(pole),
        }),
        air: AtmosphereModel {
            rayleigh: Vec3::new(0.7, 1.0, 1.4),
            mie: haze * 8.5,
            mie_absorption: (Vec3::splat(1.0) - haze) * 1.8,
            scale_height: 0.0135,
            haze_height: 0.0115,
            anisotropy: 0.62,
        },
        clouds: CloudStyle::NONE,
        relief_scale: 0.0022,
        exposure: 0.74,
        saturation: 0.94,
        regolith: 0.0,
        land_in_view: None,
        solid: true,
        veiled: true,
        lit_nights: false,
        tints: Tints::bare(
            hex(middle) * 0.55,
            hex(light) * 0.6,
            hex(dark) * 0.5,
            hex(dark) * 0.75,
            hex(dark),
        ),
    }
}

impl Clouded {
    fn origin(&self, p: Vec3, lod: Lod) -> Vec3 {
        // Fast at the equator, slower towards the poles: features trail back
        // into a sideways V and wind up around the polar vortices.
        let lag = self.sweep * (p.y * p.y * 1.9 + smoothstep(0.55, 1.0, p.y.abs()) * 2.4);
        let (s, c) = lag.sin_cos_det();
        let mut q = Vec3::new(p.x * c + p.z * s, p.y, p.z * c - p.x * s);
        for (step, scale) in [9.0, 5.0, 12.0, 2.8, 6.5, 3.8, 1.9].into_iter().enumerate() {
            let resolved = lod.weight(scale);
            let place = Vec3::new(q.x, q.y * 1.8, q.z) * scale + self.offset;
            let (_, slope) = noise_d(place, self.seed ^ (0x100 + step as u32));
            let slope = Vec3::new(slope.x, slope.y * 1.8, slope.z);
            q = (q + q.cross(slope) * (0.075 / scale * self.swirl * resolved)).normalize();
        }
        q
    }
}

impl SurfaceModel for Clouded {
    fn relief(&self, p: Vec3, lod: Lod) -> Relief {
        let s = self.seed;
        let q = self.origin(p, lod);
        let thin = Lod {
            max_frequency: lod.max_frequency * 0.40,
        };
        let long = Vec3::new(q.x, q.y * 3.4, q.z) + self.offset;
        let streaks = fbm(long, 1.35, 8, 0.53, s ^ 0x10, thin);
        let masses = fbm(q + self.offset, 1.5, 6, 0.54, s ^ 0x11, lod);
        // Convection cells roughen the deck where the sun heats it.
        let cells = ridged(q + self.offset, 11.0, 5, 0.56, s ^ 0x12, lod) - 0.42;
        let boil = smoothstep(-0.25, 0.45, noise(p * 1.9 + self.offset, s ^ 0x13));
        Relief {
            height: streaks * 0.45 + masses * 0.35 + cells * boil * 0.40 * self.texture,
            channels: [streaks, masses, cells * boil, q.y],
        }
    }

    fn material(&self, p: Vec3, relief: &Relief, _slope: f32, lod: Lod) -> Material {
        let [streaks, masses, cells, _] = relief.channels;
        let fine = fbm(p + self.offset, 21.0, 5, 0.6, self.seed ^ 0x20, lod);
        let tone = 0.52 + streaks * 0.66 + masses * 0.36 + cells * 0.16;
        let mut colour = self.dark.lerp(self.middle, smoothstep(-0.10, 0.55, tone));
        colour = colour.lerp(self.light, smoothstep(0.38, 1.15, tone));
        let collar = smoothstep(0.66, 0.86, p.y.abs() + streaks * 0.05);
        colour = colour.lerp(self.pole * (1.0 + streaks * 0.18), collar * 0.6);
        Material::matte(colour * (1.0 + clamp01(cells) * 0.10 + fine * 0.05))
    }
}
