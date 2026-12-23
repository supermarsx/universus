//! Carbon worlds: graphite plains, tar seas and pale diamond ranges.

use super::super::atmosphere::AtmosphereModel;
use super::super::clouds::CloudStyle;
use super::super::det::Det;
use super::super::features::{craters, plates};
use super::super::noise::{eroded_fbm, fbm, ridged, warp, Lod};
use super::super::{quantile_on_sphere, Rolls};
use super::{hex, GlobeSpec, Material, Relief, SurfaceModel, Tints};
use crate::math::{clamp01, smoothstep, Vec3};
use crate::PlanetVisualProfile;

struct Carbon {
    seed: u32,
    offset: Vec3,
    tar_level: f32,
    crystals: f32,
    graphite: Vec3,
    soot: Vec3,
    dust: Vec3,
    crystal: Vec3,
}

pub(super) fn spec(profile: &PlanetVisualProfile) -> GlobeSpec {
    let mut rolls = Rolls::new(profile.seed, 0xCA2B);
    let diamond = profile.archetype_key.contains("diamond");
    let palettes = [
        // Graphite, soot, dust, crystal, haze.
        (0x4A4E56, 0x1E2024, 0x7A6E62, 0xC8DCE8, 0x9C8C78),
        (0x50484A, 0x221C1E, 0x8C6850, 0xE4DCD0, 0xB08868),
        (0x424C50, 0x181E22, 0x5E7470, 0xB8E4E0, 0x7CA09C),
        (0x4C4858, 0x1C1A26, 0x746484, 0xD8D0F0, 0x9488AC),
    ];
    let (graphite, soot, dust, crystal, haze) = palettes[rolls.pick(palettes.len())];
    let mut surface = Carbon {
        seed: profile.seed as u32 ^ (profile.seed >> 32) as u32,
        offset: rolls.offset(),
        tar_level: 0.0,
        crystals: if diamond {
            rolls.range(0.75, 1.0)
        } else {
            rolls.range(0.25, 0.50)
        },
        graphite: hex(graphite),
        soot: hex(soot),
        dust: hex(dust),
        crystal: hex(crystal),
    };
    let lod = Lod {
        max_frequency: 24.0,
    };
    let share = rolls.range(0.10, 0.34);
    surface.tar_level = quantile_on_sphere(share, |p| surface.basins(p, lod).0);
    let haze = hex(haze);
    let density = profile.atmosphere_density.clamp(0.25, 0.7);
    GlobeSpec {
        surface: Box::new(surface),
        air: AtmosphereModel {
            rayleigh: Vec3::new(0.8, 1.2, 2.0) * density,
            mie: haze * (8.0 * density),
            mie_absorption: Vec3::new(0.4, 0.7, 1.0) * density,
            scale_height: 0.0115,
            haze_height: 0.0085,
            anisotropy: 0.66,
        },
        clouds: CloudStyle {
            coverage: rolls.range(0.04, 0.13),
            opacity: 0.60,
            colour: haze.lerp(Vec3::splat(0.75), 0.4),
            storms: 2,
            storm_size: 0.34,
            streak: 2.2,
            frequency: 2.0,
        },
        relief_scale: 0.046,
        exposure: 1.40,
        saturation: 1.10,
        regolith: 0.10,
        land_in_view: None,
        solid: true,
        veiled: false,
        lit_nights: false,
        tints: Tints {
            deep: hex(soot) * 0.5,
            shelf: hex(soot),
            snow: hex(crystal),
            ..Tints::bare(
                hex(graphite),
                hex(dust),
                hex(soot),
                hex(graphite) * 0.7,
                hex(crystal),
            )
        },
    }
}

impl Carbon {
    fn basins(&self, p: Vec3, lod: Lod) -> (f32, Vec3) {
        let base = p + self.offset;
        let q = base + warp(base, 1.6, 4, self.seed ^ 0x01, lod) * 0.24;
        (fbm(q, 1.4, 9, 0.52, self.seed ^ 0x02, lod), q)
    }
}

impl SurfaceModel for Carbon {
    fn relief(&self, p: Vec3, lod: Lod) -> Relief {
        let s = self.seed;
        let (basin, q) = self.basins(p, lod);
        let above = basin - self.tar_level;
        if above <= 0.0 {
            return Relief {
                height: 0.0,
                channels: [above, 0.0, 0.0, 0.0],
            };
        }
        let inland = smoothstep(0.0, 0.14, above);
        let (hills, _) = eroded_fbm(q, 4.2, 9, 0.54, s ^ 0x03, lod);
        let crests = ridged(q, 4.2, 7, 0.54, s ^ 0x04, lod);
        // Crystal grows in faceted fields along the ranges.
        // It covers whole regions and only frays along the crests: a net of thin
        // pale lines around the globe looks like a fault.
        let region = fbm(q, 2.1, 8, 0.56, s ^ 0x07, lod);
        let field = smoothstep(
            0.42 - self.crystals * 0.28,
            0.80 - self.crystals * 0.28,
            region + (crests - 0.5) * 0.30,
        );
        let (edge, tone) = plates(q * 34.0, s ^ 0x05);
        let facets = (tone - 0.5) * 0.5 + (0.30 - edge) * 0.5;
        let facets = facets * field * lod.weight(60.0);
        let pits = craters(p, 1.9, 7, 0.26, s ^ 0x06, lod);
        Relief {
            height: above * 0.28
                + inland * (hills * 0.13 + crests * 0.26)
                + facets * 0.055
                + pits.height * 4.5 * inland,
            channels: [above, field, tone, hills],
        }
    }

    fn material(&self, p: Vec3, relief: &Relief, slope: f32, lod: Lod) -> Material {
        let s = self.seed;
        let base = p + self.offset;
        let [above, field, tone, hills] = relief.channels;
        let grain = fbm(base, 27.0, 5, 0.64, s ^ 0x20, lod);
        if above <= 0.0 {
            let sheen = fbm(base, 5.0, 5, 0.6, s ^ 0x21, lod);
            // Thin tar over the shallows shows the ground below.
            let shallow = smoothstep(-0.085, 0.0, above + sheen * 0.03).sq();
            let bed = self.graphite.lerp(self.soot, 0.55) * (0.80 + grain * 0.2);
            let tar = self.soot * (0.42 + sheen * 0.12);
            return Material {
                water: 0.85 - shallow * 0.45,
                ..Material::matte(tar.lerp(bed, shallow * 0.85))
            };
        }
        let regions = fbm(base, 1.9, 7, 0.56, s ^ 0x22, lod);
        let mut ground = self.graphite.lerp(
            self.soot,
            smoothstep(-0.05, 0.55, regions - hills * 0.3) * 0.75,
        );
        ground = ground.lerp(
            self.dust,
            smoothstep(0.08, 0.60, -regions + hills * 0.35) * 0.65,
        );
        // Tar stains the shore, in some places far inland.
        let stain = smoothstep(0.10, 0.0, above + grain * 0.05 + hills * 0.05);
        ground = ground.lerp(self.soot, stain * 0.72);
        let glitter = 0.62 + tone * 0.55;
        ground = ground.lerp(
            self.graphite
                .lerp(self.crystal * glitter, 0.45 + field * 0.40),
            clamp01(field * 1.1) * (1.0 - stain * 0.7) * (0.45 + self.crystals * 0.40),
        );
        ground = ground.lerp(self.graphite * 0.8, smoothstep(0.35, 1.0, slope) * 0.25);
        Material::matte(ground * (1.0 + grain * 0.24))
    }
}
