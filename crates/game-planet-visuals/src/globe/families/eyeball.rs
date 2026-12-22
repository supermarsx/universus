//! Worlds that always turn the same face to their star. Either a thawed sea
//! in a shell of ice, or a baked desert with a green ring before the ice.
//! Both are built in rings around the point under the star, like an eye.

use super::super::atmosphere::AtmosphereModel;
use super::super::clouds::CloudStyle;
use super::super::features::{gullies, plates, towns};
use super::super::noise::{eroded_fbm, fbm, ridged, warp, Lod};
use super::super::{substellar_point, Rolls};
use super::{hex, GlobeSpec, Material, Relief, SurfaceModel, Tints};
use crate::math::{clamp01, smoothstep, Vec3};
use crate::PlanetVisualProfile;

struct Eyeball {
    seed: u32,
    offset: Vec3,
    star: Vec3,
    /// Cosine of the angle from the star at which ice takes over.
    thaw: f32,
    desert: bool,
    sea: f32,
    /// How much land rises between the open sea and the ice.
    rim: f32,
    /// Burnt or salt-covered ground in the middle of a desert.
    pan: Vec3,
    deep: Vec3,
    shelf: Vec3,
    sand: Vec3,
    rust: Vec3,
    green: Vec3,
    ice: Vec3,
    blue: Vec3,
}

/// The middle of the eye. It lies between the point under the star and the
/// viewer: strictly under the star it would slip over the edge of the disc in
/// all but the full phase, and with it all that makes these worlds special.
fn eye_centre(sun: Vec3) -> Vec3 {
    let towards = 0.80 + 0.30 * (sun.z - 0.68).clamp(-1.4, 0.32);
    let aside = (sun.x * sun.x + sun.y * sun.y).sqrt().max(1e-3);
    let reach = (1.0 - towards * towards).sqrt() / aside;
    Vec3::new(sun.x * reach, sun.y * reach, towards)
}

pub(super) fn spec(profile: &PlanetVisualProfile, sun: Vec3) -> GlobeSpec {
    let mut rolls = Rolls::new(profile.seed, 0xE7EB);
    let desert = profile.archetype_key.contains("twilight");
    let seas = [
        (0x07284E, 0x2C8CA4),
        (0x0A3450, 0x3CA89C),
        (0x141E4C, 0x4078B4),
    ];
    let lands = [
        (0xC09058, 0x8E4A28, 0x3C5A2C),
        (0xB88060, 0x7C3A28, 0x2C5644),
        (0xC8A878, 0x9A6038, 0x5A5A2C),
        (0xB07850, 0x74382A, 0x4C3C5A),
    ];
    let pans = [0x35241F, 0xE6DAC2, 0x4A2018, 0x2A2A30];
    let (deep, shelf) = seas[rolls.pick(seas.len())];
    let (sand, rust, green) = lands[rolls.pick(lands.len())];
    GlobeSpec {
        surface: Box::new(Eyeball {
            seed: profile.seed as u32 ^ (profile.seed >> 32) as u32,
            offset: rolls.offset(),
            star: substellar_point(profile, eye_centre(sun)),
            thaw: if desert {
                rolls.range(0.42, 0.54)
            } else {
                rolls.range(0.58, 0.74)
            },
            desert,
            sea: rolls.range(-0.10, 0.22),
            rim: rolls.range(-0.10, 0.34),
            pan: hex(pans[rolls.pick(pans.len())]),
            deep: hex(deep),
            shelf: hex(shelf),
            sand: hex(sand),
            rust: hex(rust),
            green: hex(green),
            ice: hex(0xE8EEF2),
            blue: hex(0x86AAC4),
        }),
        air: AtmosphereModel {
            rayleigh: Vec3::new(2.0, 4.8, 10.2) * 0.62,
            mie: Vec3::splat(1.5),
            mie_absorption: Vec3::splat(0.2),
            scale_height: 0.0125,
            haze_height: 0.0055,
            anisotropy: 0.72,
        },
        clouds: CloudStyle {
            coverage: if desert { 0.10 } else { 0.17 },
            opacity: 0.90,
            colour: Vec3::new(0.93, 0.95, 0.98),
            storms: 3,
            storm_size: 0.40,
            streak: 1.3,
            frequency: rolls.range(1.8, 2.3),
        },
        relief_scale: 0.040,
        exposure: 0.92,
        saturation: 1.10,
        regolith: 0.0,
        land_in_view: None,
        solid: true,
        veiled: false,
        lit_nights: false,
        tints: Tints {
            deep: hex(deep),
            shelf: hex(shelf),
            plant: hex(green),
            grass: hex(green).lerp(hex(sand), 0.45),
            ..Tints::bare(
                hex(sand),
                hex(sand) * 1.25,
                hex(rust) * 0.6,
                hex(rust),
                hex(rust),
            )
        },
    }
}

impl SurfaceModel for Eyeball {
    fn relief(&self, p: Vec3, lod: Lod) -> Relief {
        let s = self.seed;
        let base = p + self.offset;
        let q = base + warp(base, 1.7, 4, s ^ 0x01, lod) * 0.22;
        let crust = fbm(q, 1.5, 9, 0.53, s ^ 0x02, lod);
        // Winds and currents push the thaw line about.
        let warm = p.dot(self.star) + fbm(q, 2.6, 6, 0.55, s ^ 0x03, lod) * 0.13 - self.thaw;
        let (hills, gradient) = eroded_fbm(q, 4.0, 9, 0.52, s ^ 0x04, lod);
        let crests = ridged(q, 4.6, 7, 0.52, s ^ 0x05, lod);
        // 1 in the middle of the eye, 0 where the ice begins.
        let inward = warm / (1.0 - self.thaw);
        let above = if self.desert {
            // Lakes only gather near the ice, where the air is cool.
            crust - self.sea + smoothstep(0.18, 0.42, inward) * 1.2
        } else {
            let open = smoothstep(0.25, 0.60, inward);
            crust - self.sea + self.rim * (1.0 - open) - 0.42 * open
        };
        let land = if self.desert {
            smoothstep(-0.26, -0.24, above)
        } else {
            smoothstep(0.0, 0.012, above)
        };
        let frozen = smoothstep(0.03, -0.05, warm);

        let mut crack = 0.0_f32;
        let mut floe = 0.0;
        let fine = warp(base, 9.0, 3, s ^ 0x06, lod) * 0.022;
        for (level, scale) in [2.4_f32, 7.0, 19.0].into_iter().enumerate() {
            let resolved = lod.weight(scale * 2.5);
            if resolved <= 0.0 {
                break;
            }
            let (edge, tone) = plates((q + fine) * scale, s ^ (0x40 + level as u32));
            // Near the thaw line the ice breaks up into floes.
            let loose = smoothstep(-0.30, 0.02, warm);
            let width = [0.022, 0.030, 0.045][level] * (0.6 + 2.6 * loose);
            let line = smoothstep(width, width * 0.25, edge) * resolved;
            crack = crack.max(line * [1.0, 0.8, 0.5][level] * (0.45 + 0.55 * loose));
            if level == 2 {
                floe = smoothstep(0.02, 0.0, warm - (tone - 0.45) * 0.13) * (1.0 - line);
            }
        }
        let mountains = smoothstep(0.05, 0.40, above) * (0.25 + 0.75 * land);
        let carve = if self.desert {
            gullies(p, gradient * 0.5, 14.0, 4, s ^ 0x07, lod) * land
        } else {
            0.0
        };
        let height = land * (above.clamp(0.0, 0.5) * 0.25 + hills * 0.10)
            + mountains * crests * 0.42
            + carve * 0.028
            + frozen * (0.030 - crack * 0.055 * (1.0 - land * 0.7));
        Relief {
            height,
            channels: [warm, above, crack, frozen.max(floe) + land * 2.0],
        }
    }

    fn material(&self, p: Vec3, relief: &Relief, slope: f32, lod: Lod) -> Material {
        let s = self.seed;
        let base = p + self.offset;
        let [warm, above, crack, packed] = relief.channels;
        let land = f32::from(u8::from(packed >= 2.0));
        let ice = clamp01(packed - land * 2.0);
        let grain = fbm(base, 26.0, 5, 0.62, s ^ 0x20, lod);
        let drift = fbm(base, 3.0, 7, 0.57, s ^ 0x21, lod);
        let mut snow = self
            .ice
            .lerp(self.blue, smoothstep(0.0, 0.6, drift - above * 0.4) * 0.62);
        snow = snow.lerp(self.blue * 0.45, crack * 0.75 * (1.0 - land));
        snow = snow.lerp(hex(0x6A6A70), smoothstep(0.45, 1.0, slope) * land * 0.6);

        let depth = (-above).max(0.0) + 0.02;
        let sea = self.shelf.lerp(self.deep, smoothstep(0.0, 0.16, depth));
        let sea = sea.lerp(self.shelf, smoothstep(0.16, 0.0, warm) * 0.35);
        let inward = warm / (1.0 - self.thaw);
        let mut ground = self.sand.lerp(self.rust, smoothstep(-0.1, 0.5, drift));
        ground = ground.lerp(self.rust * 0.55, smoothstep(0.35, 0.95, slope) * 0.55);
        let belt = if self.desert {
            smoothstep(0.42, 0.24, inward + drift * 0.10)
        } else {
            smoothstep(0.02, 0.30, 0.42 - above + drift * 0.3)
        };
        ground = ground.lerp(self.green, belt * 0.85);
        if self.desert {
            let burnt = smoothstep(0.56, 0.98, inward + drift * 0.30 + grain * 0.05);
            // A pale pan needs darker ground around it.
            let pale = smoothstep(0.3, 0.6, self.pan.y);
            let around = smoothstep(0.30, 0.50, inward) * pale * 0.75;
            ground = ground.lerp(self.rust, around);
            ground = ground.lerp(self.pan * (1.0 + drift * 0.35), burnt * 0.88);
        }
        let open = sea.lerp(ground, land);
        let frost = ice.max(smoothstep(0.05, -0.02, warm + grain * 0.03) * land);
        // People live along the thaw line, which draws the eye at night too.
        let mild = smoothstep(-0.16, 0.04, inward) * smoothstep(0.42, 0.16, inward);
        let lit = towns(base, mild * 0.8, s ^ 0x31, lod);
        Material {
            lights: Vec3::new(1.0, 0.62, 0.28) * (lit * 1.7 + mild * mild * 0.06),
            water: (1.0 - land) * (1.0 - frost),
            ..Material::matte(open.lerp(snow, frost) * (1.0 + grain * 0.13))
        }
    }
}
