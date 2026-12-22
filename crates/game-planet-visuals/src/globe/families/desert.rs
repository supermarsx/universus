//! Dry worlds: dune seas, canyon systems, layered mesas and dust.

use super::super::atmosphere::AtmosphereModel;
use super::super::clouds::CloudStyle;
use super::super::det::Det;
use super::super::features::{craters, gullies};
use super::super::noise::{eroded_fbm, fbm, noise, ridged, turn, warp, Lod};
use super::super::Rolls;
use super::{hex, GlobeSpec, Material, Relief, SurfaceModel, Tints};
use crate::math::{clamp01, smoothstep, Vec3};
use crate::PlanetVisualProfile;

struct Desert {
    seed: u32,
    offset: Vec3,
    wind: Vec3,
    cap: f32,
    crater_density: f32,
    sand: Vec3,
    pale: Vec3,
    rust: Vec3,
    dark: Vec3,
}

pub(super) fn spec(profile: &PlanetVisualProfile) -> GlobeSpec {
    let mut rolls = Rolls::new(profile.seed, 0xDE5E);
    let key = profile.archetype_key.as_str();
    let mars = key.contains("mars");
    let palettes = [
        // Sand, pale dust, iron red, dark basalt, haze.
        (0xB87448, 0xD8AC80, 0x96401E, 0x4A2C22, 0xD89C6C),
        (0xC29460, 0xE2C898, 0xA25828, 0x5C4030, 0xE0B884),
        (0xAC6040, 0xCE926C, 0x84301A, 0x422622, 0xCC8660),
        (0xC4A070, 0xE8D4AE, 0x98663C, 0x56463A, 0xD8C098),
    ];
    let choice = if mars {
        [0, 2][rolls.pick(2)]
    } else {
        rolls.pick(palettes.len())
    };
    let (sand, pale, rust, dark, haze) = palettes[choice];
    let haze = hex(haze);
    let density = profile.atmosphere_density.clamp(0.25, 0.85);
    let turn = rolls.range(0.0, std::f32::consts::TAU);
    let cold = profile.temperature_c < 12;
    let surface = Desert {
        seed: profile.seed as u32 ^ (profile.seed >> 32) as u32,
        offset: rolls.offset(),
        wind: Vec3::new(turn.cos_det(), 0.35, turn.sin_det()).normalize(),
        cap: if mars || cold {
            rolls.range(0.86, 0.93)
        } else {
            2.0
        },
        crater_density: if mars { 0.50 } else { 0.18 },
        sand: hex(sand),
        pale: hex(pale),
        rust: hex(rust),
        dark: hex(dark),
    };
    GlobeSpec {
        surface: Box::new(surface),
        air: AtmosphereModel {
            rayleigh: Vec3::new(0.7, 1.0, 1.5) * density,
            mie: haze * (7.0 * density),
            mie_absorption: Vec3::new(0.2, 0.8, 1.9) * density,
            scale_height: 0.012,
            haze_height: 0.0095,
            anisotropy: 0.62,
        },
        clouds: CloudStyle {
            coverage: (profile.cloud_density * 0.5 + 0.02).clamp(0.05, 0.15),
            opacity: 0.55,
            colour: hex(pale).lerp(Vec3::splat(0.9), 0.35),
            storms: 2,
            storm_size: 0.4,
            streak: 2.6,
            frequency: 1.9,
        },
        relief_scale: 0.046,
        exposure: 0.84,
        saturation: 1.02,
        regolith: 0.25,
        land_in_view: None,
        solid: true,
        veiled: false,
        lit_nights: false,
        tints: Tints::bare(hex(sand), hex(pale), hex(dark), hex(rust), hex(rust)),
    }
}

impl SurfaceModel for Desert {
    fn relief(&self, p: Vec3, lod: Lod) -> Relief {
        let s = self.seed;
        let base = p + self.offset;
        let q = base + warp(base, 1.5, 3, s ^ 0x01, lod) * 0.26;
        let plateau = fbm(q, 1.25, 6, 0.50, s ^ 0x02, lod);
        let (hills, gradient) = eroded_fbm(q, 4.0, 9, 0.44, s ^ 0x03, lod);
        // Sand collects in the basins; rock stands clear of it.
        let drift = fbm(q, 6.5, 6, 0.58, s ^ 0x0B, lod);
        let dunes = smoothstep(0.06, -0.34, plateau + hills * 0.25 + drift * 0.16);

        // Step the high ground into mesas with worn cliffs.
        let raw = plateau * 0.9 + hills * 0.28;
        let steps = raw * 6.5;
        let whole = steps.floor();
        let part = steps - whole;
        let terrace = (whole + smoothstep(0.30, 0.72, part)) / 6.5;
        let mesa = raw + (terrace - raw) * 0.72 * (1.0 - dunes);

        // Rift canyons: long, warped cuts, deepest where the crust is high.
        let line = noise(turn(q) * 1.15 + Vec3::splat(8.4), s ^ 0x04)
            + fbm(q, 5.0, 5, 0.5, s ^ 0x05, lod) * 0.075;
        let region = smoothstep(-0.05, 0.35, noise(base * 1.05, s ^ 0x06) + plateau * 0.4);
        let canyon = smoothstep(0.075, 0.018, line.abs()) * region;
        let branch = ridged(q, 6.0, 5, 0.5, s ^ 0x07, lod);
        let tributary =
            smoothstep(0.22, 0.02, line.abs()) * smoothstep(0.62, 0.95, branch) * region;
        let cut = canyon.max(tributary * 0.55);

        // Dune crests lie across the wind and wander with it.
        let sway = fbm(base, 5.5, 4, 0.55, s ^ 0x08, lod);
        let crest = |frequency: f32, bend: f32| {
            let phase = base.dot(self.wind) * frequency + sway * bend * 0.45;
            let wave = (phase.sin_det() * 0.5 + 0.5) * lod.weight(frequency * 0.32);
            wave * wave
        };
        let ripple = crest(270.0, 26.0) * 0.55 + crest(560.0, 44.0) * 0.45;

        let holes = craters(p, 1.7, 7, self.crater_density, s ^ 0x09, lod);
        let carve = gullies(p, gradient * 0.55, 13.0, 4, s ^ 0x0A, lod);
        let height = mesa * 0.44 - cut * 0.46
            + dunes * (ripple * 0.007 + drift * 0.022)
            + carve * 0.032 * (1.0 - dunes)
            + holes.height * 6.5 * (1.0 - dunes * 0.8);
        Relief {
            height,
            channels: [raw, dunes, cut, ripple],
        }
    }

    fn material(&self, p: Vec3, relief: &Relief, slope: f32, lod: Lod) -> Material {
        let s = self.seed;
        let base = p + self.offset;
        let [raw, dunes, cut, ripple] = relief.channels;
        let regions = fbm(base, 1.5, 6, 0.56, s ^ 0x20, lod);
        let grain = fbm(base, 28.0, 5, 0.64, s ^ 0x21, lod);
        let streaks = fbm(
            base + self.wind * (base.dot(self.wind) * -0.72),
            9.0,
            5,
            0.58,
            s ^ 0x22,
            lod,
        );
        let mut ground = self.sand.lerp(self.rust, smoothstep(-0.05, 0.50, regions));
        // Layered rock shows as bands that follow the height.
        let bands = noise(Vec3::new(raw * 21.0, 3.7, regions * 1.5), s ^ 0x23);
        ground = ground.lerp(self.pale, clamp01(bands * 0.55) * (1.0 - dunes) * 0.60);
        ground = ground.lerp(self.dark, clamp01(-bands * 0.55) * (1.0 - dunes) * 0.55);
        // Wind strips some provinces down to dark basalt.
        let stripped = smoothstep(0.12, 0.52, streaks * 0.55 - regions * 0.75 + 0.05);
        ground = ground.lerp(self.dark, stripped * 0.80 * (1.0 - dunes * 0.6));
        ground = ground.lerp(self.pale, dunes * (0.28 + ripple * 0.12));
        ground = ground.lerp(self.dark, smoothstep(0.35, 1.0, slope) * 0.38);
        ground = ground.lerp(self.rust * 0.62, cut * 0.62);
        ground = ground * (1.0 + grain * 0.18 + streaks * 0.10);

        let edge = fbm(base, 8.0, 5, 0.6, s ^ 0x24, lod);
        let frost = smoothstep(self.cap - 0.012, self.cap + 0.022, p.y.abs() + edge * 0.045);
        ground = ground.lerp(hex(0xF0ECE8) * (0.94 + grain * 0.08), frost * 0.94);
        Material::matte(ground)
    }
}
