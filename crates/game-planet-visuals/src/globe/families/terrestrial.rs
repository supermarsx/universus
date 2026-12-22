//! Worlds with open water: temperate continents and global oceans.

use super::super::atmosphere::AtmosphereModel;
use super::super::clouds::CloudStyle;
use super::super::det::Det;
use super::super::features::{gullies, towns};
use super::super::noise::{eroded_fbm, fbm, noise, ridged, turn, warp, Lod};
use super::super::{quantile_on_sphere, Rolls};
use super::{hex, GlobeSpec, Material, Relief, SurfaceModel, Tints};
use crate::math::{clamp01, smoothstep, Vec3};
use crate::PlanetVisualProfile;

struct Palette {
    forest: Vec3,
    grass: Vec3,
    steppe: Vec3,
    sand: Vec3,
    rock: Vec3,
    deep: Vec3,
    open: Vec3,
    shelf: Vec3,
    /// Stains of dry ground: iron-red and chalk-pale.
    iron: Vec3,
    chalk: Vec3,
    tundra: Vec3,
    snow: Vec3,
}

const IRON: u32 = 0x9A5834;
const CHALK: u32 = 0xE2CEA6;
const TUNDRA: u32 = 0x777258;
const SNOW: u32 = 0xECF1F6;

struct Terrestrial {
    seed: u32,
    offset: Vec3,
    continent_frequency: f32,
    sea_level: f32,
    warmth: f32,
    wetness: f32,
    island_arcs: f32,
    /// Share of the globe that carries lights at night.
    settled: f32,
    palette: Palette,
}

pub(super) fn temperate(profile: &PlanetVisualProfile) -> GlobeSpec {
    let mut rolls = Rolls::new(profile.seed, 0x7E44);
    let key = profile.archetype_key.as_str();
    let has = |part: &str| key.contains(part);
    let continent_frequency = if has("megacontinent") {
        rolls.range(0.62, 0.78)
    } else if has("archipelago") {
        rolls.range(2.1, 2.7)
    } else {
        rolls.range(0.95, 1.45)
    };
    // A globe shows one side only, so extreme shares would hide the family.
    let water = if has("archipelago") {
        profile.ocean_fraction.clamp(0.66, 0.84)
    } else if has("low-water") {
        profile.ocean_fraction.clamp(0.16, 0.30)
    } else {
        profile.ocean_fraction.clamp(0.42, 0.70)
    };
    let mut warmth = 0.86 + (profile.temperature_c as f32 - 14.0) * 0.007;
    let mut wetness = rolls.range(0.02, 0.20);
    if has("ice-age") {
        warmth = warmth.min(0.62);
    }
    if has("swamp-jungle") {
        warmth = warmth.max(1.0);
        wetness += 0.30;
    }
    if has("low-water") {
        wetness -= 0.22;
    }
    let forests = [0x244A22, 0x1C462C, 0x354E20, 0x1F4F3C, 0x46481E];
    let grasses = [0x5E7838, 0x4F7842, 0x7A7F3C, 0x4C7C5C, 0x8A783A];
    let sands = [0xB89668, 0xC4A47C, 0xAC7E56, 0xBCA280, 0xB08A54];
    let green = rolls.pick(forests.len());
    let surface = Terrestrial {
        seed: profile.seed as u32 ^ (profile.seed >> 32) as u32,
        offset: rolls.offset(),
        continent_frequency,
        sea_level: 0.0,
        warmth: warmth.clamp(0.45, 1.15),
        wetness,
        island_arcs: 0.6,
        settled: 0.5,
        palette: Palette {
            forest: hex(forests[green]),
            grass: hex(grasses[green]),
            steppe: hex(0xA3925A),
            sand: hex(sands[rolls.pick(sands.len())]),
            rock: hex(0x7B6B5A),
            deep: hex(0x061B40),
            open: hex(0x0D3F73),
            shelf: hex(0x2F9AA6),
            iron: hex(IRON),
            chalk: hex(CHALK),
            tundra: hex(TUNDRA),
            snow: hex(SNOW),
        },
    }
    .with_water(water);
    let land_in_view = if has("archipelago") { 0.22 } else { 0.42 };
    let density = profile.atmosphere_density.clamp(0.4, 1.0);
    let tints = surface.palette.tints();
    GlobeSpec {
        surface: Box::new(surface),
        air: blue_air(0.50 + density * 0.32),
        clouds: CloudStyle {
            coverage: (profile.cloud_density * 0.50 + 0.07).clamp(0.16, 0.40),
            opacity: 0.94,
            colour: Vec3::new(0.93, 0.95, 0.98),
            storms: 5,
            storm_size: 0.36,
            streak: 1.55,
            frequency: rolls.range(1.7, 2.3),
        },
        relief_scale: 0.040,
        exposure: 1.0,
        saturation: 1.14,
        regolith: 0.0,
        land_in_view: Some(land_in_view),
        solid: true,
        veiled: false,
        lit_nights: false,
        tints,
    }
}

pub(super) fn ocean(profile: &PlanetVisualProfile) -> GlobeSpec {
    let mut rolls = Rolls::new(profile.seed, 0x0CEA);
    // Cobalt, tropical teal, slate: all water, but never the same water.
    let waters = [
        (0x041848, 0x0A408A, 0x2CA2C0),
        (0x03244C, 0x075684, 0x38BEB8),
        (0x051E3A, 0x12486C, 0x4CA8A8),
        (0x02303C, 0x086C70, 0x58CCA0),
    ];
    let (deep, open, shelf) = waters[rolls.pick(waters.len())];
    let warmth = (0.90 + (profile.temperature_c as f32 - 14.0) * 0.006).clamp(0.62, 1.10);
    let surface = Terrestrial {
        seed: profile.seed as u32 ^ (profile.seed >> 32) as u32,
        offset: rolls.offset(),
        continent_frequency: rolls.range(1.9, 2.5),
        sea_level: 0.0,
        warmth,
        wetness: 0.22,
        island_arcs: 1.0,
        settled: 0.12,
        palette: Palette {
            forest: hex(0x2C4E30),
            grass: hex(0x5A7044),
            steppe: hex(0x90905C),
            sand: hex(0xD8C294),
            rock: hex(0x5E564E),
            deep: hex(deep),
            open: hex(open),
            shelf: hex(shelf),
            iron: hex(IRON),
            chalk: hex(CHALK),
            tundra: hex(TUNDRA),
            snow: hex(SNOW),
        },
    }
    .with_water(profile.ocean_fraction.clamp(0.90, 0.97));
    let tints = surface.palette.tints();
    GlobeSpec {
        surface: Box::new(surface),
        air: blue_air(0.70),
        clouds: CloudStyle {
            coverage: (profile.cloud_density * 0.40 + 0.06).clamp(0.20, 0.38),
            opacity: 0.95,
            colour: Vec3::new(0.94, 0.96, 0.99),
            storms: 9,
            storm_size: 0.46,
            streak: 1.8,
            frequency: rolls.range(1.6, 2.2),
        },
        relief_scale: 0.034,
        exposure: 1.06,
        saturation: 1.12,
        regolith: 0.0,
        land_in_view: Some(0.03),
        solid: true,
        veiled: false,
        lit_nights: false,
        tints,
    }
}

/// Seas of ammonia or methane under a coloured sky, with ground to match.
pub(super) fn exotic(profile: &PlanetVisualProfile) -> GlobeSpec {
    let mut rolls = Rolls::new(profile.seed, 0xE807);
    let titan = profile.archetype_key.contains("hydrocarbon");
    // Low growth, plains, dry plains, sand, rock, deep, open, shelf, iron,
    // chalk, tundra, frost, air, haze.
    let worlds: [[u32; 14]; 3] = if titan {
        [
            [
                0x5C3C20, 0x8A5E30, 0xA87C44, 0xC49858, 0x5A4838, 0x14100E, 0x2C2018, 0x5C4428,
                0x7C4420, 0xD0A868, 0x8C6C44, 0xE4CCA0, 0xE09848, 0xD88C3C,
            ],
            [
                0x4C4428, 0x7C6C38, 0x98844C, 0xBCA468, 0x54503C, 0x10140E, 0x202A1C, 0x4C5434,
                0x745428, 0xC8B478, 0x7C7450, 0xDCD4B0, 0xC8A850, 0xC09C44,
            ],
            [
                0x643020, 0x90503C, 0xB07450, 0xC89470, 0x5C4440, 0x1A0E12, 0x361C20, 0x683C38,
                0x84382C, 0xD8AC90, 0x906450, 0xE8D0C0, 0xE08860, 0xD87C58,
            ],
        ]
    } else {
        [
            [
                0x3C2C54, 0x6C5488, 0x9880A8, 0xC4B0C8, 0x605470, 0x0C2C38, 0x1C5C68, 0x68B8B0,
                0x70406C, 0xDCD0E0, 0x8C84A4, 0xF0ECF6, 0x90A8E8, 0xB8A8D8,
            ],
            [
                0x6C2C3C, 0x9C4C54, 0xB87C6C, 0xD4B494, 0x68504C, 0x1C2050, 0x34448C, 0x7C9CD0,
                0x8C3834, 0xE4D0B4, 0x907468, 0xF4ECE4, 0xD0A0B0, 0xE0B0A8,
            ],
            [
                0x1C4C54, 0x3C7C7C, 0x7CA494, 0xCCC498, 0x5C6460, 0x2C1840, 0x583478, 0xA47CC0,
                0x906438, 0xE4DCB8, 0x7C8C84, 0xECF4F0, 0x80C8C0, 0xA0D0C0,
            ],
        ]
    };
    let c = worlds[rolls.pick(3)].map(hex);
    let surface = Terrestrial {
        seed: profile.seed as u32 ^ (profile.seed >> 32) as u32,
        offset: rolls.offset(),
        continent_frequency: rolls.range(1.1, 1.9),
        sea_level: 0.0,
        warmth: rolls.range(0.72, 0.95),
        wetness: rolls.range(-0.06, 0.12),
        island_arcs: 0.7,
        settled: 0.12,
        palette: Palette {
            forest: c[0],
            grass: c[1],
            steppe: c[2],
            sand: c[3],
            rock: c[4],
            deep: c[5],
            open: c[6],
            shelf: c[7],
            iron: c[8],
            chalk: c[9],
            tundra: c[10],
            snow: c[11],
        },
    }
    .with_water(if titan {
        rolls.range(0.16, 0.38)
    } else {
        rolls.range(0.38, 0.66)
    });
    let thick = if titan { 1.0 } else { 0.75 };
    let tints = surface.palette.tints();
    GlobeSpec {
        surface: Box::new(surface),
        air: AtmosphereModel {
            rayleigh: c[12] * (5.4 * thick),
            mie: c[13] * (3.8 * thick),
            mie_absorption: (Vec3::splat(1.0) - c[13]) * (0.9 * thick),
            scale_height: 0.0130,
            haze_height: 0.0085,
            anisotropy: 0.68,
        },
        clouds: CloudStyle {
            coverage: rolls.range(0.10, 0.24),
            opacity: 0.80,
            colour: c[11].lerp(c[13], 0.30),
            storms: 5,
            storm_size: 0.38,
            streak: 1.7,
            frequency: rolls.range(1.7, 2.3),
        },
        relief_scale: 0.040,
        exposure: 1.0,
        saturation: if titan { 0.98 } else { 1.12 },
        regolith: 0.0,
        land_in_view: Some(if titan { 0.62 } else { 0.42 }),
        solid: true,
        veiled: false,
        lit_nights: false,
        tints,
    }
}

fn blue_air(density: f32) -> AtmosphereModel {
    AtmosphereModel {
        rayleigh: Vec3::new(2.1, 5.2, 11.8) * density,
        mie: Vec3::splat(2.2 * density),
        mie_absorption: Vec3::splat(0.25),
        scale_height: 0.0125,
        haze_height: 0.0055,
        anisotropy: 0.72,
    }
}

impl Palette {
    fn tints(&self) -> Tints {
        Tints {
            ground: self.steppe,
            pale: self.sand,
            dark: self.tundra,
            rock: self.rock,
            accent: self.iron,
            snow: self.snow,
            deep: self.deep,
            shelf: self.shelf,
            plant: self.forest,
            grass: self.grass,
        }
    }
}

impl Terrestrial {
    fn with_water(mut self, share: f32) -> Self {
        let lod = Lod {
            max_frequency: 40.0,
        };
        self.sea_level = quantile_on_sphere(share, |p| self.crust(p, lod).0);
        self
    }

    /// Crust height before the sea fills it, and the mountain belt strength.
    fn crust(&self, p: Vec3, lod: Lod) -> (f32, f32, Vec3) {
        let s = self.seed;
        let f = self.continent_frequency;
        let base = p + self.offset;
        let bend = warp(base, f * 1.2, 3, s ^ 0x01, lod);
        let q = base + bend * (0.42 / f);
        let continents = fbm(q, f, 4, 0.50, s ^ 0x02, lod);
        let coast = fbm(q, f * 6.5, 8, 0.56, s ^ 0x03, lod);
        let seam = noise(turn(q) * (f * 1.25) + Vec3::splat(5.2), s ^ 0x04);
        let active = smoothstep(-0.35, 0.25, noise(base * 1.3, s ^ 0x05));
        let belt = smoothstep(0.30, 0.0, seam.abs()) * active;
        let arc_line = smoothstep(0.11, 0.0, seam.abs()) * active;
        let peaks = ridged(q, 11.0, 5, 0.5, s ^ 0x06, lod);
        let arcs = arc_line * smoothstep(0.42, 0.95, peaks) * self.island_arcs;
        let crust = continents + coast * 0.135 + belt * 0.10 + arcs * 0.62;
        (crust, belt, q)
    }
}

impl SurfaceModel for Terrestrial {
    fn land(&self, p: Vec3, lod: Lod) -> f32 {
        f32::from(self.crust(p, lod).0 > self.sea_level)
    }

    fn relief(&self, p: Vec3, lod: Lod) -> Relief {
        let s = self.seed;
        let (crust, belt, q) = self.crust(p, lod);
        let above = crust - self.sea_level;
        if above <= 0.0 {
            // Sea floor shows through as colour only; the surface is level.
            let floor = fbm(q, 6.0, 5, 0.55, s ^ 0x07, lod);
            let trench = ridged(q, 2.6, 4, 0.5, s ^ 0x08, lod);
            let depth = -above * (1.0 + floor * 0.55) + (0.5 - trench).max(0.0) * 0.06;
            return Relief {
                height: 0.0,
                channels: [-depth.max(1e-4), 0.0, belt, floor],
            };
        }
        let inland = smoothstep(0.0, 0.22, above);
        let (hills, gradient) = eroded_fbm(q, 4.2, 9, 0.44 + 0.08 * belt, s ^ 0x09, lod);
        let crests = ridged(q, 7.0, 7, 0.52, s ^ 0x0A, lod);
        let rise = clamp01(hills * 0.62 + 0.42);
        let uplift = belt * smoothstep(0.02, 0.16, above);
        let mountains = uplift * (0.25 + 0.95 * rise) * (0.35 + 0.85 * crests);
        let carve = if uplift + inland > 0.05 {
            gullies(p, gradient * (0.25 + uplift), 15.0, 4, s ^ 0x0B, lod)
        } else {
            0.0
        };
        let height = above * 0.30
            + inland * (rise * 0.15 + crests * 0.05 * (0.25 + 0.75 * belt))
            + mountains * 0.78
            + carve * (0.004 * inland + 0.085 * uplift);
        Relief {
            height: height.max(0.002),
            channels: [above, height, belt, carve],
        }
    }

    fn material(&self, p: Vec3, relief: &Relief, slope: f32, lod: Lod) -> Material {
        let s = self.seed;
        let c = &self.palette;
        let base = p + self.offset;
        let latitude = p.y.abs();
        let climate = fbm(base, 2.1, 5, 0.55, s ^ 0x20, lod);
        let grain = fbm(base, 26.0, 5, 0.62, s ^ 0x21, lod);
        let above = relief.channels[0];
        let height = relief.channels[1].max(0.0);
        let warmth = self.warmth - latitude.pow_det(2.1) * 0.92 - height * 0.42
            + climate * 0.10
            + grain * 0.035;

        if above <= 0.0 {
            let depth = -above;
            let near = (-depth * 34.0).exp_det();
            let shelf = (-depth * 9.0).exp_det();
            let mut colour = c
                .deep
                .lerp(c.open, shelf * 0.85 + 0.15 * clamp01(climate + 0.4));
            colour = colour.lerp(c.shelf, near * 0.82);
            colour = colour * (1.0 + relief.channels[3] * 0.16 + grain * 0.05);
            // Pack ice, broken into floes along its edge.
            let floes = fbm(base, 19.0, 5, 0.6, s ^ 0x22, lod);
            let frozen = smoothstep(0.10, 0.02, warmth + floes * 0.075);
            let ice = c.snow * 0.92 * (0.86 + grain * 0.16);
            return Material {
                albedo: colour.lerp(ice, frozen * 0.95),
                water: 1.0 - frozen,
                glow: Vec3::ZERO,
                lights: Vec3::ZERO,
            };
        }

        let belts = 0.20 * (-(latitude * latitude) / 0.03).exp_det()
            - 0.24 * (-((latitude - 0.42) * (latitude - 0.42)) / 0.026).exp_det()
            + 0.13 * (-((latitude - 0.78) * (latitude - 0.78)) / 0.03).exp_det();
        let seaside = (-above * 9.0).exp_det() * 0.12;
        let moisture = 0.50 + self.wetness + belts + climate * 0.52 + seaside + grain * 0.07
            - relief.channels[3] * 0.05;

        let mut ground = c.sand.lerp(c.steppe, smoothstep(0.24, 0.42, moisture));
        ground = ground.lerp(c.grass, smoothstep(0.38, 0.56, moisture));
        ground = ground.lerp(c.forest, smoothstep(0.46, 0.80, moisture + grain * 0.06));
        // Iron-rich and pale patches keep dry land from reading as one colour.
        let dry = smoothstep(0.50, 0.24, moisture);
        let strata = fbm(base, 7.0, 5, 0.6, s ^ 0x23, lod);
        ground = ground.lerp(c.iron, dry * clamp01(strata * 0.9) * 0.60);
        ground = ground.lerp(c.chalk, dry * clamp01(-strata * 0.9) * 0.45);

        ground = ground.lerp(c.tundra, smoothstep(0.42, 0.24, warmth) * 0.85);
        let bare = smoothstep(0.34, 0.85, slope + grain * 0.12).max(smoothstep(
            0.42,
            0.72,
            height + grain * 0.06,
        ));
        ground = ground.lerp(c.rock * (0.92 + strata * 0.20), bare * 0.80);
        let beach = smoothstep(0.012, 0.0, above) * 0.55;
        ground = ground.lerp(c.sand, beach);
        ground = ground * (1.0 + grain * 0.13 + relief.channels[3] * 0.06 * relief.channels[2]);

        // Snow lies on level, cold ground and slides off cliffs.
        let snow = smoothstep(0.20, 0.08, warmth + slope * 0.10 - height * 0.12);
        let snow_colour = c.snow * (0.93 + grain * 0.08);
        ground = ground.lerp(snow_colour, snow);

        let lights = self.lights(base, above, warmth, moisture, lod);
        Material {
            albedo: ground,
            water: 0.0,
            glow: Vec3::ZERO,
            lights,
        }
    }
}

impl Terrestrial {
    fn lights(&self, base: Vec3, above: f32, warmth: f32, moisture: f32, lod: Lod) -> Vec3 {
        if self.settled <= 0.0 {
            return Vec3::ZERO;
        }
        let s = self.seed;
        let region = fbm(base, 3.1, 4, 0.55, s ^ 0x30, lod);
        let coast = (-above * 11.0).exp_det() * 0.35;
        let habitable = smoothstep(0.22, 0.45, warmth) * smoothstep(0.18, 0.40, moisture);
        let spread = smoothstep(0.45 - self.settled * 0.5, 0.85, region * 0.6 + coast + 0.35);
        let people = spread * habitable;
        let lit = towns(base, people * 0.85, s ^ 0x31, lod);
        // The suburbs between the points glow faintly.
        Vec3::new(1.0, 0.60, 0.26) * (lit * 1.6 + people * people * 0.035)
    }
}
