//! Gas and ice giants. Colour bands and streaks are carried along a flow of
//! opposed jets, eddies and vortices, so storms wind up what they touch.

use super::super::atmosphere::AtmosphereModel;
use super::super::clouds::CloudStyle;
use super::super::det::Det;
use super::super::noise::{exp_fast, fbm, noise, noise_d, Lod};
use super::super::Rolls;
use super::{hex, GlobeSpec, Material, Relief, SurfaceModel, Tints};
use crate::math::{clamp01, smoothstep, Vec3};
use crate::PlanetVisualProfile;

/// The colours and temper of one kind of giant.
#[derive(Clone, Copy)]
pub(crate) struct Look {
    pub(crate) zones: [u32; 3],
    pub(crate) belts: [u32; 3],
    pub(crate) polar: u32,
    pub(crate) storm: u32,
    pub(crate) haze: u32,
    /// Strength of the eddies.
    turbulence: f32,
    /// How far belts stand out from zones.
    contrast: f32,
    /// Heat that shines through the belts.
    pub(crate) heat: f32,
    /// White high clouds, as on Neptune.
    wisps: f32,
}

const fn look(
    zones: [u32; 3],
    belts: [u32; 3],
    [polar, storm, haze]: [u32; 3],
    [turbulence, contrast, heat, wisps]: [f32; 4],
) -> Look {
    Look {
        zones,
        belts,
        polar,
        storm,
        haze,
        turbulence,
        contrast,
        heat,
        wisps,
    }
}

const TAN: Look = look(
    [0xE9DFCB, 0xD9C4A0, 0xEDE6DA],
    [0x9A6444, 0xB58558, 0x7C5240],
    [0x8C8B88, 0xB4553A, 0xD8C8B0],
    [1.0, 1.0, 0.0, 0.0],
);
const RUST: Look = look(
    [0xE6CBA6, 0xD8AC80, 0xF0E2CC],
    [0x8E4630, 0xA8603C, 0x6A3A32],
    [0x7C6C66, 0xE8D8C0, 0xDDB890],
    [1.25, 1.0, 0.0, 0.0],
);
const OLIVE: Look = look(
    [0xDCDCC2, 0xC6C09A, 0xE8E4D4],
    [0x76785A, 0x98885E, 0x5E6656],
    [0x687878, 0xC88A50, 0xCED0B4],
    [0.9, 0.95, 0.0, 0.1],
);
const STEEL: Look = look(
    [0xD6DEE2, 0xB4C2CC, 0xE8EAE8],
    [0x6A7C8C, 0x8E8A86, 0x4E6074],
    [0x5C6C80, 0xD8A078, 0xC0D0DC],
    [1.1, 0.9, 0.0, 0.2],
);
const PLUM: Look = look(
    [0xDCC8D0, 0xC4A4B4, 0xEADFE2],
    [0x7A4C66, 0x966A74, 0x563C58],
    [0x6C5C78, 0xE8C8A8, 0xD0B4C4],
    [1.0, 0.95, 0.0, 0.0],
);
const GOLD: Look = look(
    [0xEADBB4, 0xDFC896, 0xF0E6CC],
    [0xC0A06C, 0xCDB07E, 0xA88C64],
    [0x9A9A8A, 0xF2E8D2, 0xE8D8B0],
    [0.45, 0.62, 0.0, 0.0],
);
const HONEY: Look = look(
    [0xE8D0A8, 0xDDBE92, 0xEFE0C8],
    [0xB08C68, 0x9C7C62, 0xC4A078],
    [0x7E8894, 0xF4ECDC, 0xE4CCA4],
    [0.5, 0.7, 0.0, 0.0],
);
const EMBER: Look = look(
    [0x5C4444, 0x7A5248, 0x4C4450],
    [0x2A2028, 0x3C2A2C, 0x221C26],
    [0x342C38, 0x8C5038, 0xB06848],
    [1.2, 0.9, 1.0, 0.0],
);
const COBALT_HOT: Look = look(
    [0x4E6890, 0x62799C, 0x3C5078],
    [0x1C2440, 0x2A3050, 0x181C34],
    [0x222C4C, 0x7C90B0, 0x5C80C0],
    [1.1, 0.9, 0.75, 0.2],
);
const SULFUR: Look = look(
    [0xEEDC88, 0xE0C462, 0xF2EAB8],
    [0xB08834, 0xC49C40, 0x8C7038],
    [0x8E9064, 0x9A5A2C, 0xE8D27C],
    [1.1, 0.85, 0.0, 0.0],
);
const BRIMSTONE: Look = look(
    [0xE8C878, 0xD8A450, 0xEEDCA4],
    [0xA05C28, 0xB87830, 0x74482C],
    [0x80704C, 0xF0E0B0, 0xE0B860],
    [1.2, 0.95, 0.0, 0.0],
);
const PEARL: Look = look(
    [0xE8E6E2, 0xD8D8DA, 0xF0EEE8],
    [0xB0ACAA, 0xC0BAB4, 0x98989E],
    [0xA8AEB8, 0xC8B49C, 0xE0E4EC],
    [0.7, 0.75, 0.0, 0.1],
);
const LILAC: Look = look(
    [0xE6CCD6, 0xD8B4C8, 0xEEE0E4],
    [0xB08CB0, 0xC49CB0, 0x9078A4],
    [0x9C90BC, 0xF4E4DC, 0xE0BCD4],
    [0.55, 0.6, 0.0, 0.0],
);
const PEACH: Look = look(
    [0xF0D4BC, 0xE6BCA0, 0xF4E6D8],
    [0xCC947C, 0xD8A488, 0xB07C74],
    [0xB09CA0, 0xFAF0E4, 0xF0CCB4],
    [0.55, 0.6, 0.0, 0.0],
);
const MIDNIGHT: Look = look(
    [0x4C5878, 0x5E6484, 0x707490],
    [0x222840, 0x303450, 0x3A3048],
    [0x283048, 0x8C7888, 0x4C5C90],
    [1.0, 0.9, 0.15, 0.1],
);
const AMMONIA: Look = look(
    [0xF0E8DC, 0xE4D8C8, 0xF6F2EA],
    [0xB48C70, 0xC8A888, 0x8C7468],
    [0x8E98A6, 0xC8683C, 0xE8DED0],
    [1.4, 1.0, 0.0, 0.2],
);
const GRAPHITE: Look = look(
    [0x9CAAB0, 0x7E9098, 0xB8C4C8],
    [0x3A4A54, 0x50606A, 0x2C3840],
    [0x44545E, 0xD8E8F0, 0x90B0BC],
    [1.1, 0.95, 0.0, 0.4],
);
const DUST_ROSE: Look = look(
    [0xD8BCA8, 0xC8A090, 0xE4D2C4],
    [0x8A6464, 0xA07870, 0x6E5058],
    [0x74707C, 0xF0E0CC, 0xD0B0A4],
    [0.8, 0.8, 0.0, 0.0],
);

const NEPTUNE: Look = look(
    [0x3F6FC8, 0x4E84D8, 0x3462B8],
    [0x2448A0, 0x2E58B0, 0x1C3A8C],
    [0x28489C, 0x162C68, 0x5C94E8],
    [0.75, 0.75, 0.0, 1.0],
);
const TEAL: Look = look(
    [0x7CC4C8, 0x94D4D2, 0x6CB4BE],
    [0x4C98A4, 0x5CA8B0, 0x3E8494],
    [0xB4DCD8, 0x2C6878, 0x90D8DC],
    [0.45, 0.5, 0.0, 0.5],
);
const URANIAN: Look = look(
    [0xA8D8DC, 0xB4E0E0, 0x9CD0D8],
    [0x8CC4D0, 0x98CCD4, 0x80B8C8],
    [0xD4ECE8, 0x6CA8B8, 0xB0E0E4],
    [0.35, 0.40, 0.0, 0.35],
);
const AZURE: Look = look(
    [0x6C9CD4, 0x84B0DC, 0x5C8CC8],
    [0x3C68AC, 0x4C7CB8, 0x305898],
    [0x88A8D0, 0xE8F0F8, 0x84B4EC],
    [0.8, 0.8, 0.0, 0.8],
);
const JADE: Look = look(
    [0x7CB49C, 0x94C4AC, 0x6CA490],
    [0x3E7C70, 0x4E8C7C, 0x306860],
    [0x9CC4B8, 0xE4ECD8, 0x90CCB4],
    [0.7, 0.7, 0.0, 0.5],
);
const INDIGO: Look = look(
    [0x6C6CB8, 0x8080C4, 0x5C5CA8],
    [0x3C3880, 0x4A4890, 0x2E2C6C],
    [0x5C64A8, 0xB8B4E0, 0x8488DC],
    [0.8, 0.8, 0.0, 0.7],
);
const HAZE_GREY: Look = look(
    [0xB0C0C8, 0xBCCACC, 0xA4B4C0],
    [0x8498A4, 0x94A4AC, 0x748894],
    [0xC8D0D4, 0x586C7C, 0xB8CCD8],
    [0.4, 0.5, 0.0, 0.4],
);
const HAZE_SAND: Look = look(
    [0xD0C0A4, 0xDCD0B8, 0xC4B294],
    [0xA49274, 0xB4A284, 0x8E8068],
    [0xB8B4A4, 0xF0E8D8, 0xDCCCAC],
    [0.45, 0.55, 0.0, 0.2],
);
const HOT_TEAL: Look = look(
    [0x4C8C98, 0x64A0A8, 0x3C7484],
    [0x1C3C50, 0x284C5C, 0x182C40],
    [0x284858, 0xA8D4D8, 0x60A8B8],
    [1.0, 0.9, 0.55, 0.4],
);

pub(crate) fn look_of(profile: &PlanetVisualProfile, icy: bool) -> Look {
    let mut rolls = Rolls::new(profile.seed, 0x6A5C);
    let key = profile.archetype_key.as_str();
    let has = |part: &str| key.contains(part);
    let table: &[Look] = if has("hot-jupiter") {
        &[EMBER, COBALT_HOT, EMBER]
    } else if has("hot-neptune") {
        &[HOT_TEAL, COBALT_HOT]
    } else if has("saturn") {
        &[GOLD, HONEY, DUST_ROSE]
    } else if has("sulfur") {
        &[SULFUR, BRIMSTONE]
    } else if has("helium") {
        &[PEARL, STEEL]
    } else if has("puffy") {
        &[LILAC, PEACH]
    } else if has("rogue") {
        &[MIDNIGHT, GRAPHITE]
    } else if has("diamond") {
        &[GRAPHITE, STEEL]
    } else if has("ammonia") {
        &[AMMONIA, TAN, PEARL]
    } else if has("cold-jupiter") {
        &[STEEL, AMMONIA, OLIVE, TAN]
    } else if has("storm-gas") {
        &[RUST, AMMONIA, PLUM]
    } else if has("gas-dwarf") {
        &[DUST_ROSE, OLIVE, HAZE_SAND, PEACH, STEEL]
    } else if has("uranus") {
        &[URANIAN, TEAL]
    } else if has("neptune-like") || has("blue-ice") {
        &[NEPTUNE, AZURE]
    } else if has("sub-neptune") {
        &[HAZE_GREY, HAZE_SAND, TEAL, LILAC, JADE]
    } else if has("mini-neptune") {
        &[AZURE, HAZE_GREY, JADE, INDIGO]
    } else if icy {
        &[NEPTUNE, TEAL, AZURE, URANIAN, INDIGO, JADE]
    } else {
        &[TAN, RUST, OLIVE, PLUM, HONEY, STEEL]
    };
    table[rolls.pick(table.len())]
}

/// Steps by which the flow is followed backwards, and the turn per step of
/// the strongest jet.
const STEPS: usize = 15;
const DRIFT: f32 = 0.036;

struct Band {
    /// Northern edge, as the sine of the latitude.
    edge: f32,
    colour: Vec3,
    /// Zones are high bright cloud, belts are deeper and warmer.
    belt: bool,
    /// Width over which the band melts into its neighbours.
    soft: f32,
    /// Wind along the northern edge.
    wind: f32,
    /// Waves that travel along the northern edge.
    train: Train,
}

/// A row of waves on a jet: plumes, hooks and festoons grow from it.
struct Train {
    /// Waves around the planet, as doublings of a base number.
    base: u32,
    doublings: u32,
    /// Push per step, and the reach to both sides of the jet.
    push: f32,
    reach: f32,
    /// Phase at each step, which moves with the jet.
    phase: [(f32, f32); STEPS],
}

impl Train {
    /// Sine and cosine of the wave at a place on the unit circle.
    fn wave(&self, x: f32, z: f32, step: usize) -> (f32, f32) {
        let mut turn = (1.0, 0.0);
        for _ in 0..self.base {
            turn = (turn.0 * x - turn.1 * z, turn.0 * z + turn.1 * x);
        }
        for _ in 0..self.doublings {
            turn = (turn.0 * turn.0 - turn.1 * turn.1, 2.0 * turn.0 * turn.1);
        }
        let (s, c) = self.phase[step];
        (turn.1 * c + turn.0 * s, turn.0 * c - turn.1 * s)
    }
}

struct Vortex {
    centre: Vec3,
    east: Vec3,
    north: Vec3,
    radius: f32,
    /// Length over height.
    long: f32,
    spin: f32,
    colour: Vec3,
    strength: f32,
}

impl Vortex {
    /// Offset along and across, in radii, and the distance from the middle.
    fn place(&self, p: Vec3) -> Option<(f32, f32, f32)> {
        let offset = p - self.centre;
        let reach = self.radius * self.long * 3.0;
        if offset.dot(offset) > reach * reach {
            return None;
        }
        let e = offset.dot(self.east) / (self.radius * self.long);
        let n = offset.dot(self.north) / self.radius;
        Some((e, n, (e * e + n * n).sqrt()))
    }
}

struct Giant {
    seed: u32,
    offset: Vec3,
    bands: Vec<Band>,
    storms: Vec<Vortex>,
    look: Look,
    polar: Vec3,
    hood: f32,
    wisp: Vec3,
    detail: f32,
}

pub(super) fn gas(profile: &PlanetVisualProfile) -> GlobeSpec {
    giant(profile, false)
}

pub(super) fn icy(profile: &PlanetVisualProfile) -> GlobeSpec {
    giant(profile, true)
}

fn giant(profile: &PlanetVisualProfile, icy: bool) -> GlobeSpec {
    let mut rolls = Rolls::new(profile.seed, 0x6A5D);
    let look = look_of(profile, icy);
    let hot = look.heat > 0.3;
    let mut bands = Vec::new();
    let mut y = -1.0;
    let mut belt = rolls.pick(2) == 0;
    let mut heading = 1.0;
    // Some giants show a few broad bands, others very many narrow ones.
    let broad = if icy {
        rolls.range(1.0, 2.6)
    } else {
        0.55 * rolls.range(0.0, 1.55).exp_det()
    };
    let contrast = look.contrast * rolls.range(0.72, 1.15);
    let smooth = rolls.range(0.7, 1.7);
    let average = (hex(look.zones[0]) + hex(look.belts[0])) * 0.5;
    while y < 1.0 {
        // Bands grow narrower away from the equator.
        let slim = 1.0 - 0.45 * y * y;
        let share = rolls.range(0.0, 1.0);
        let width = (0.045 + 0.20 * share * share) * broad * slim;
        y += width;
        let source = if belt { look.belts } else { look.zones };
        let colour = hex(source[rolls.pick(3)]) * rolls.range(0.90, 1.08);
        let wind = heading * rolls.range(0.4, 1.0);
        let start = rolls.range(0.0, std::f32::consts::TAU);
        let (base, doublings) = (5 + rolls.pick(5) as u32, 1 + rolls.pick(3) as u32);
        let waves = (base << doublings) as f32;
        bands.push(Band {
            edge: y,
            colour: average.lerp(colour, contrast * rolls.range(0.45, 1.0)),
            belt,
            soft: (width * rolls.range(0.20, 0.75) * smooth).clamp(0.012, 0.16)
                * if icy { 1.7 } else { 1.0 },
            wind,
            train: Train {
                base,
                doublings,
                push: width.min(0.12)
                    * rolls.range(0.0, 0.20)
                    * look.turbulence.min(1.2)
                    * if icy { 0.55 } else { 1.0 },
                reach: (width * 0.45).clamp(0.020, 0.07),
                phase: std::array::from_fn(|step| {
                    (start + wind * DRIFT * waves * step as f32).sin_cos_det()
                }),
            },
        });
        heading = -heading;
        // Now and then two belts or two zones lie side by side.
        if rolls.range(0.0, 1.0) < 0.86 {
            belt = !belt;
        }
    }

    let mut storms: Vec<Vortex> = Vec::new();
    let great = rolls.range(0.0, 1.0) < if icy { 0.55 } else { 0.62 };
    let minor = 3 + rolls.pick(if icy { 3 } else { 9 });
    for index in 0..minor + 1 {
        let main = index == 0;
        if main && !great {
            continue;
        }
        let side = if rolls.pick(2) == 0 { 1.0 } else { -1.0 };
        let y = side
            * if main {
                rolls.range(0.24, 0.48)
            } else {
                rolls.range(0.18, 0.80)
            };
        // The great storm belongs on the side that is shown.
        let turn = if main {
            rolls.range(0.75, 2.2)
        } else {
            rolls.range(0.0, std::f32::consts::TAU)
        };
        // Large storms sit where a belt meets a zone, held by both jets.
        let y = if main {
            bands
                .iter()
                .map(|band| band.edge)
                .filter(|edge| edge * side > 0.16 && edge * side < 0.62)
                .fold(y, |best: f32, edge| {
                    if (edge - y).abs() < (best - y).abs() || best == y {
                        edge
                    } else {
                        best
                    }
                })
        } else {
            y
        };
        let ring = (1.0 - y * y).sqrt();
        let (sine, cosine) = turn.sin_cos_det();
        let centre = Vec3::new(ring * cosine, y, ring * sine);
        let east = Vec3::new(centre.z, 0.0, -centre.x).normalize();
        let (plain, dark) = (rolls.pick(3), rolls.pick(5));
        let colour = if (main && plain > 0) || (!main && plain == 0) {
            hex(look.storm)
        } else if !main && dark == 0 {
            hex(look.belts[2]) * 0.85
        } else {
            hex(look.zones[2]) * if hot { 1.5 } else { 1.12 }
        };
        storms.push(Vortex {
            centre,
            east,
            north: centre.cross(east),
            radius: if main {
                rolls.range(0.060, 0.135)
            } else {
                rolls.range(0.012, 0.040)
            },
            long: rolls.range(1.25, 2.1),
            spin: -side * rolls.range(2.6, 4.8),
            colour,
            strength: if main {
                rolls.range(0.62, 0.92)
            } else {
                rolls.range(0.35, 0.75)
            },
        });
    }
    if rolls.range(0.0, 1.0) < 0.35 {
        // A string of small white ovals along one latitude.
        let y = rolls.range(0.38, 0.66) * if rolls.pick(2) == 0 { 1.0 } else { -1.0 };
        let ring = (1.0 - y * y).sqrt();
        let (from, gap) = (rolls.range(0.3, 1.2), rolls.range(0.15, 0.24));
        for index in 0..5 + rolls.pick(4) {
            let turn = from + gap * (index as f32 + rolls.range(-0.14, 0.14));
            let (sine, cosine) = turn.sin_cos_det();
            let centre = Vec3::new(ring * cosine, y, ring * sine);
            let east = Vec3::new(centre.z, 0.0, -centre.x).normalize();
            storms.push(Vortex {
                centre,
                east,
                north: centre.cross(east),
                radius: rolls.range(0.014, 0.025),
                long: 1.35,
                spin: -y.signum() * 3.0,
                colour: hex(look.zones[2]) * if hot { 1.4 } else { 1.08 },
                strength: 0.6,
            });
        }
    }
    let haze = hex(look.haze);
    GlobeSpec {
        surface: Box::new(Giant {
            seed: profile.seed as u32 ^ (profile.seed >> 32) as u32,
            offset: rolls.offset(),
            bands,
            storms,
            look,
            polar: hex(look.polar),
            hood: rolls.range(0.72, 0.90),
            wisp: hex(look.zones[2]).lerp(Vec3::splat(0.95), if hot { 0.12 } else { 0.75 }),
            detail: if icy { 0.55 } else { 1.0 },
        }),
        air: AtmosphereModel {
            rayleigh: Vec3::new(0.8, 1.5, 2.6) * if icy { 1.0 } else { 0.55 },
            mie: haze * if icy { 7.5 } else { 5.0 },
            mie_absorption: (Vec3::splat(1.0) - haze) * 1.6,
            scale_height: 0.010,
            haze_height: 0.0072,
            anisotropy: 0.60,
        },
        clouds: CloudStyle::NONE,
        relief_scale: 0.0014,
        exposure: if hot { 1.05 } else { 0.80 },
        saturation: 1.0,
        regolith: 0.0,
        land_in_view: None,
        solid: false,
        veiled: false,
        lit_nights: false,
        tints: Tints::bare(
            hex(look.zones[0]),
            hex(look.zones[2]),
            hex(look.belts[0]),
            hex(look.belts[2]),
            hex(look.storm),
        ),
    }
}

impl Giant {
    fn wind(&self, y: f32) -> f32 {
        let next = self.band_index(y);
        let north = &self.bands[next];
        let (south_edge, south_wind) = match next.checked_sub(1) {
            Some(i) => (self.bands[i].edge, self.bands[i].wind),
            None => (-1.0, 0.0),
        };
        let t = smoothstep(south_edge, north.edge, y);
        south_wind + (north.wind - south_wind) * t
    }

    fn band_index(&self, y: f32) -> usize {
        self.bands
            .partition_point(|band| band.edge < y)
            .min(self.bands.len() - 1)
    }

    /// Band colour, and how much of a belt it is.
    fn band(&self, y: f32) -> (Vec3, f32) {
        let i = self.band_index(y);
        let here = &self.bands[i];
        let belt = f32::from(u8::from(here.belt));
        let south = i.checked_sub(1).map(|i| &self.bands[i]);
        let north = self.bands.get(i + 1);
        let soft = 0.5 * here.soft;
        let (mut colour, mut deep) = (here.colour, belt);
        if let Some(other) = south {
            let share = 0.5 * smoothstep(soft, 0.0, y - other.edge);
            colour = colour.lerp(other.colour, share);
            deep += (f32::from(u8::from(other.belt)) - deep) * share;
        }
        if let Some(other) = north {
            let share = 0.5 * smoothstep(soft, 0.0, here.edge - y);
            colour = colour.lerp(other.colour, share);
            deep += (f32::from(u8::from(other.belt)) - deep) * share;
        }
        (colour, deep)
    }

    /// The jet closest to a latitude.
    fn nearest_jet(&self, y: f32) -> &Band {
        let i = self.band_index(y);
        match i.checked_sub(1) {
            Some(south) if y - self.bands[south].edge < self.bands[i].edge - y => {
                &self.bands[south]
            }
            _ => &self.bands[i],
        }
    }

    /// Follows the flow backwards to where the air at `p` came from.
    fn origin(&self, p: Vec3, lod: Lod) -> Vec3 {
        // From fine eddies, stirred last, to the broad ones.
        const SCALES: [f32; 5] = [34.0, 15.0, 7.5, 22.0, 4.2];
        let mut q = p;
        let mut wake = 0.0_f32;
        for storm in &self.storms {
            if let Some((e, n, d)) = storm.place(p) {
                // The jets part in front of a storm and close behind it, so
                // the air beside it comes from nearer its latitude.
                let part = smoothstep(2.3, 0.7, d) * 0.72 * storm.strength;
                q = q - storm.north * (n * storm.radius * part);
                let behind = smoothstep(0.4, 1.2, e.abs()) * smoothstep(2.9, 1.3, e.abs());
                wake = wake.max(behind * smoothstep(1.3, 0.3, n.abs()));
            }
        }
        q = q.normalize();
        // Waves come in trains, with calm stretches between.
        let trains = clamp01(0.25 + noise(p * 2.3 + self.offset, self.seed ^ 0x41) * 1.5);
        // Uneven spacing: the wave is read a little to the side.
        let (ragged, uneven) = (
            noise(p * 5.5 + self.offset, self.seed ^ 0x42) * 0.16,
            noise(p * 11.0 + self.offset, self.seed ^ 0x43) * 0.05,
        );
        let slip = ragged + uneven;
        for step in 0..STEPS {
            let wind = self.wind(q.y);
            q = q + Vec3::new(q.z, 0.0, -q.x) * (wind * DRIFT);
            for storm in &self.storms {
                if let Some((e, n, d)) = storm.place(q) {
                    if d < 2.4 {
                        let turn = storm.spin / STEPS as f32 * smoothstep(2.4, 0.2, d);
                        q = q
                            + storm.east * (n * turn * storm.radius * storm.long)
                            + storm.north * (-e * turn * storm.radius);
                    }
                }
            }
            let jet = self.nearest_jet(q.y);
            let across = (q.y - jet.edge) / jet.train.reach;
            if across.abs() < 2.4 && jet.train.push > 0.0 {
                let ring = (q.x * q.x + q.z * q.z).sqrt().max(1e-3);
                let (x, z) = (q.x / ring, q.z / ring);
                let (x, z) = (x + z * slip, z - x * slip);
                let length = (x * x + z * z).sqrt();
                let (sine, cosine) = jet.train.wave(x / length, z / length, step);
                let fall = exp_fast(-across * across) * trains * jet.train.push;
                let along = cosine * across * fall * 0.8;
                q = q + Vec3::new(q.z * along, sine * fall * ring, -q.x * along);
            }
            let scale = SCALES[step % SCALES.len()];
            let resolved = lod.weight(scale * 0.8);
            if resolved > 0.0 {
                let place = Vec3::new(q.x, q.y * 1.7, q.z) * scale + self.offset;
                let (_, slope) = noise_d(place, self.seed ^ (0x100 + step as u32));
                let slope = Vec3::new(slope.x, slope.y * 1.7, slope.z);
                // Eddies feed on the shear between the jets.
                let shear = 0.40 + 0.70 * (1.0 - wind.abs()).max(0.0) + wake * 0.9;
                let polar = 1.0 + smoothstep(0.6, 0.95, q.y.abs()) * 0.8;
                let size = 0.080 / scale * self.look.turbulence * shear * polar * resolved;
                q = q + q.cross(slope) * size;
            }
            q = q.normalize();
        }
        q
    }
}

impl SurfaceModel for Giant {
    fn relief(&self, p: Vec3, lod: Lod) -> Relief {
        let q = self.origin(p, lod);
        // Streaks run along the wind, so they are fine across it.
        let place = Vec3::new(q.x, q.y * 8.0, q.z) + self.offset;
        let lod = Lod {
            max_frequency: lod.max_frequency * 0.32,
        };
        let streaks = fbm(place, 1.5, 7, 0.56, self.seed ^ 0x21, lod) * self.detail;
        let broad = noise(place * 0.62, self.seed ^ 0x22);
        let (_, belt) = self.band(q.y + streaks * 0.016);
        let mut height = streaks * 0.30 - belt * 0.12;
        let mut storm_lift = 0.0_f32;
        for storm in &self.storms {
            if let Some((_, _, d)) = storm.place(p) {
                storm_lift = storm_lift.max(smoothstep(1.3, 0.2, d) * storm.strength);
            }
        }
        height += storm_lift * 0.4;
        Relief {
            height,
            channels: [q.y, streaks, broad, belt],
        }
    }

    fn material(&self, p: Vec3, relief: &Relief, _slope: f32, lod: Lod) -> Material {
        let [y, streaks, broad, _] = relief.channels;
        let (mut colour, belt) = self.band(y + streaks * 0.014 + broad * 0.010);
        // Neighbouring tints mingle along the streaks.
        let other = hex(self.look.belts[2]).lerp(hex(self.look.zones[1]), 1.0 - belt);
        let mix = clamp01(broad * 0.55 + streaks * 0.55);
        colour = colour.lerp(other, mix * 0.50 * self.look.contrast);
        colour = colour * (1.0 + streaks * 0.30 * self.look.contrast);

        let latitude = p.y.abs() + streaks * 0.03;
        let pole = smoothstep(self.hood - 0.16, self.hood + 0.10, latitude);
        colour = colour.lerp(self.polar * (1.0 + streaks * 0.2), pole * 0.72);

        for storm in &self.storms {
            let Some((e, n, d)) = storm.place(p) else {
                continue;
            };
            // The wound-up streaks carry the storm's edge out into the flow.
            let d = d + streaks * 0.42 + (y - storm.centre.y) * 0.9;
            if d < 2.2 {
                let core = smoothstep(1.18, 0.42, d);
                let collar = smoothstep(1.9, 1.25, d) * smoothstep(0.75, 1.2, d);
                colour = colour.lerp(
                    self.wisp,
                    collar * 0.16 * storm.strength * smoothstep(0.03, 0.08, storm.radius),
                );
                let rolls = 1.0 + streaks * 0.55 + (0.5 - d) * 0.20 + (n - e * 0.4) * 0.05;
                colour = colour.lerp(storm.colour * rolls, core * storm.strength);
            }
        }

        if self.look.wisps > 0.0 {
            let q = Vec3::new(p.x, p.y * 9.0, p.z) + self.offset;
            let bend = noise(p * 5.0 + self.offset, self.seed ^ 0x31) * 0.30;
            let q = q + Vec3::new(0.0, bend, 0.0);
            let thin = Lod {
                max_frequency: lod.max_frequency * 0.25,
            };
            let field = fbm(q, 1.6, 7, 0.60, self.seed ^ 0x32, thin);
            let where_ = noise(p * 2.2 + self.offset, self.seed ^ 0x33);
            let wisps = smoothstep(0.30, 1.45, field + where_ * 0.60);
            colour = colour.lerp(self.wisp, wisps * 0.85 * self.look.wisps);
        }

        let mut glow = Vec3::ZERO;
        if self.look.heat > 0.0 {
            // Thin cloud lets the hot depths shine through.
            let gap = clamp01(belt * 0.85 - streaks * 0.95 - 0.12);
            let fire = hex(0xFF5A1E).lerp(hex(0xFFB060), gap * gap);
            glow = fire * (gap * gap * 0.62 * self.look.heat);
        }
        Material {
            glow,
            ..Material::matte(colour)
        }
    }
}
