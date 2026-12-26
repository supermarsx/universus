//! Which landscape a planet shows: family, seed and climate choose the lie of
//! the land, the weather and the hour.

use super::land::{Shape, Town};
use super::sky::Weather;
use crate::globe::families::giant::look_of;
use crate::globe::families::{hex, GlobeSpec, Tints};
use crate::globe::{GlobeFamily, Rolls, MAX_DEVELOPMENT};
use crate::math::{smoothstep, Vec3};
use crate::PlanetVisualProfile;

/// What covers the ground.
#[derive(Debug, Clone, Copy)]
pub(super) struct Cover {
    pub(super) tints: Tints,
    /// Share of grass on suitable ground.
    pub(super) green: f32,
    /// Height in km above which snow lies.
    pub(super) snow_line: f32,
    /// Depth of the rock layering that shows on cliffs.
    pub(super) strata: f32,
    /// Heat in the fractures, `0..1`.
    pub(super) lava: f32,
    /// How strongly the ground catches light like ice or glass.
    pub(super) sparkle: f32,
    pub(super) haze: f32,
    /// Colour of the air compared with the globe's, `0..1`.
    pub(super) hue: f32,
    /// Waves on open water, 0 for tar or a calm lake.
    pub(super) waves: f32,
}

pub(super) struct Scene {
    pub(super) shape: Shape,
    pub(super) cover: Cover,
    pub(super) weather: Weather,
    /// Height of the viewer over the ground.
    pub(super) eye: f32,
    pub(super) sun_side: f32,
    pub(super) sun_lift: f32,
    /// Share of water wanted in the lower half of the picture.
    pub(super) water_share: Option<f32>,
}

const PLAIN: Shape = Shape {
    seed: 0,
    origin: (0.0, 0.0),
    valley: (1.6, 0.26),
    bend: 1.2,
    lean: 0.0,
    flanks: 1.3,
    horizon: 1.9,
    reach: 26.0,
    grain: 0.17,
    sharp: 0.7,
    hills: 0.11,
    mesa: 0.0,
    dunes: 0.0,
    craters: 0.0,
    boulders: 0.35,
    cracks: 0.0,
    crack_scale: 1.0,
    water: None,
    trees: 0.0,
    tree_line: 0.6,
    town: None,
    deck: false,
};

impl Town {
    /// The same settlement at a stage of construction, from 1.
    fn grown_to(self, development: u8) -> Self {
        let stage = f32::from(development);
        Self {
            radius: 0.20 + 0.19 * stage,
            tallest: 0.035 + 0.075 * stage,
            filled: 0.42 + 0.10 * stage,
            ..self
        }
    }

    /// Covers the whole view: the city belongs to the planet, not the player.
    pub(super) fn is_endless(&self) -> bool {
        self.radius > 50.0
    }

    /// Share of the lamps that burn at a place. An endless city was left long
    /// ago, so only the quarter that the player has settled is lit.
    pub(super) fn lived_in(&self, x: f32, z: f32) -> f32 {
        if !self.is_endless() {
            return 1.0;
        }
        if self.quarter <= 0.0 {
            return 0.0;
        }
        let away = ((x * x + (z - QUARTER) * (z - QUARTER)).sqrt()) / self.quarter;
        smoothstep(1.0, 0.75, away)
    }
}

/// Distance of the settled quarter of an endless city from the viewer.
const QUARTER: f32 = 1.8;

impl Scene {
    /// Leaves of the settlement what is really built, once the place is chosen.
    pub(super) fn build_up(&mut self, development: u8) {
        self.shape.town = match self.shape.town {
            Some(town) if !town.is_endless() => {
                (development > 0).then(|| town.grown_to(development))
            }
            Some(town) => Some(Town {
                quarter: if development > 0 {
                    0.40 + 0.35 * f32::from(development)
                } else {
                    0.0
                },
                ..town
            }),
            None => None,
        };
    }
}

pub(super) fn of(profile: &PlanetVisualProfile, spec: &GlobeSpec) -> Scene {
    let family = GlobeFamily::of(profile);
    let key = profile.archetype_key.as_str();
    // Planets that share a seed but not a type still differ.
    let own = key.bytes().fold(0x811C_9DC5_u32, |hash, byte| {
        (hash ^ u32::from(byte)).wrapping_mul(0x0100_0193)
    });
    let mut rolls = Rolls::new(profile.seed ^ u64::from(own), 0x5CE2);
    let has = |part: &str| key.contains(part);
    let mut shape = Shape {
        seed: profile.seed as u32 ^ (profile.seed >> 32) as u32 ^ own,
        valley: (rolls.range(0.9, 2.6), rolls.range(0.16, 0.38)),
        bend: rolls.range(0.4, 2.2),
        lean: rolls.range(-0.75, 0.75),
        flanks: rolls.range(0.7, 1.8),
        horizon: rolls.range(1.2, 2.7),
        reach: rolls.range(17.0, 38.0),
        grain: rolls.range(0.13, 0.24),
        ..PLAIN
    };
    let mut cover = Cover {
        tints: spec.tints,
        green: 0.0,
        snow_line: 9.0,
        strata: 0.35,
        lava: 0.0,
        sparkle: 0.0,
        haze: rolls.range(0.8, 1.6),
        hue: match family {
            GlobeFamily::Exotic | GlobeFamily::Clouded => 0.50,
            GlobeFamily::Desert | GlobeFamily::Lava => 0.80,
            _ => 1.0,
        },
        waves: 1.0,
    };
    let cloud_tint = if spec.clouds.coverage > 0.01 {
        spec.clouds.colour
    } else {
        Vec3::splat(0.92)
    };
    let mut weather = Weather {
        cover: rolls.range(0.10, 0.55),
        veil: rolls.range(0.0, 0.55),
        base: rolls.range(1.9, 3.2),
        thickness: rolls.range(0.8, 1.9),
        colour: cloud_tint,
    };
    let mut water_share = None;
    let mut eye = rolls.range(0.07, 0.16);
    let style = rolls.pick(4);

    match family {
        GlobeFamily::Temperate => {
            let (level, share) = [(0.02, 0.36), (0.0, 0.24), (-0.05, 0.10), (0.03, 0.46)][style];
            shape.water = Some(level);
            water_share = Some(share);
            shape.trees = rolls.range(0.35, 0.80);
            shape.tree_line = rolls.range(0.35, 0.62);
            shape.boulders = 0.04;
            cover.green = rolls.range(0.65, 1.0);
            cover.snow_line = rolls.range(0.95, 1.6);
            shape.sharp = rolls.range(0.45, 0.95);
            if has("ice-age") {
                cover.snow_line = rolls.range(0.04, 0.22);
                shape.trees *= 0.6;
            }
            if has("swamp") {
                shape.trees = 0.85;
                shape.hills = 0.06;
                cover.haze = 2.6;
            }
            if has("low-water") || has("eccentric") {
                shape.trees *= 0.35;
                cover.green *= 0.55;
            }
        }
        GlobeFamily::Ocean => {
            shape.water = Some(0.09);
            water_share = Some([0.72, 0.60, 0.80, 0.52][style]);
            shape.flanks = rolls.range(0.35, 1.0);
            shape.horizon = rolls.range(0.25, 0.9);
            shape.valley = (rolls.range(2.0, 4.0), 0.55);
            shape.trees = rolls.range(0.30, 0.75);
            shape.tree_line = 0.5;
            shape.boulders = 0.2;
            cover.green = 0.75;
            weather.cover = rolls.range(0.25, 0.60);
        }
        GlobeFamily::Desert => {
            let mars = has("mars") || has("apocalyptic");
            shape.sharp = rolls.range(0.10, 0.45);
            cover.strata = 1.0;
            cover.haze = rolls.range(1.0, 1.9);
            weather.cover = rolls.range(0.0, 0.14);
            shape.boulders = if mars { 0.65 } else { 0.30 };
            let style = if has("dune") { 0 } else { style };
            match style {
                0 => {
                    shape.dunes = rolls.range(0.065, 0.115);
                    shape.flanks *= 0.6;
                    shape.boulders = 0.05;
                }
                1 | 2 => {
                    shape.mesa = rolls.range(0.75, 1.0);
                    shape.flanks = rolls.range(0.6, 1.2);
                    shape.horizon = rolls.range(0.7, 1.4);
                    shape.dunes = if style == 2 { 0.014 } else { 0.0 };
                }
                _ => {
                    shape.sharp = rolls.range(0.5, 0.8);
                    shape.dunes = 0.022;
                }
            }
            if mars {
                shape.craters = 0.28;
                shape.dunes *= 0.35;
            }
        }
        GlobeFamily::Rocky | GlobeFamily::Moon => {
            shape.craters = rolls.range(0.45, 0.85);
            shape.boulders = rolls.range(0.45, 0.80);
            shape.sharp = rolls.range(0.10, 0.50);
            shape.flanks *= 0.75;
            shape.horizon *= 0.75;
            cover.strata = 0.15;
            if family == GlobeFamily::Moon {
                shape.sharp *= 0.4;
                shape.horizon *= 0.8;
            }
        }
        GlobeFamily::Ice => {
            cover.snow_line = rolls.range(-0.30, 0.05);
            cover.sparkle = 1.0;
            shape.cracks = rolls.range(0.020, 0.045);
            shape.crack_scale = rolls.range(0.7, 1.5);
            shape.sharp = rolls.range(0.35, 0.75);
            shape.boulders = 0.25;
            weather.cover *= if has("europa") || has("enceladus") {
                0.0
            } else {
                0.6
            };
            if style == 0 || has("snowball") {
                shape.water = Some(-0.02);
                water_share = Some(0.22);
            }
        }
        GlobeFamily::Lava => {
            shape.sharp = rolls.range(0.5, 0.95);
            shape.cracks = rolls.range(0.010, 0.022);
            shape.crack_scale = rolls.range(1.6, 2.8);
            shape.boulders = 0.45;
            cover.lava = if has("lava") { 1.0 } else { 0.62 };
            cover.haze = rolls.range(1.4, 2.4);
            weather.cover = rolls.range(0.25, 0.55);
            weather.colour = Vec3::new(0.42, 0.36, 0.34);
        }
        GlobeFamily::Sulfur => {
            shape.sharp = rolls.range(0.2, 0.6);
            shape.cracks = rolls.range(0.013, 0.020);
            shape.crack_scale = rolls.range(1.5, 2.3);
            shape.craters = 0.12;
            cover.lava = 0.35;
            cover.strata = 0.5;
        }
        GlobeFamily::Clouded => {
            shape.sharp = rolls.range(0.15, 0.6);
            shape.mesa = [0.5, 0.95, 0.25, 0.75][style];
            shape.hills = rolls.range(0.14, 0.26);
            shape.flanks *= 1.25;
            shape.dunes = [0.0, 0.0, 0.035, 0.012][style];
            shape.boulders = 0.5;
            cover.haze = rolls.range(1.5, 2.2);
            cover.strata = 0.7;
            weather.cover = rolls.range(0.55, 0.78);
            weather.veil = 0.5;
            weather.colour = spec.tints.pale * 1.6;
        }
        GlobeFamily::Carbon => {
            shape.sharp = rolls.range(0.7, 1.0);
            shape.water = Some(0.0);
            water_share = Some([0.12, 0.28, 0.34, 0.18][style]);
            cover.sparkle = 0.8;
            cover.snow_line = rolls.range(0.55, 1.0);
            cover.waves = 0.10;
            shape.boulders = 0.6;
        }
        GlobeFamily::Exotic => {
            shape.water = Some(0.0);
            water_share = Some([0.36, 0.22, 0.46, 0.30][style]);
            cover.green = rolls.range(0.45, 0.85);
            shape.trees = if has("hydrocarbon") {
                0.0
            } else {
                rolls.range(0.2, 0.6)
            };
            cover.snow_line = rolls.range(0.8, 1.4);
            cover.waves = if has("hydrocarbon") { 0.25 } else { 0.8 };
            cover.haze = rolls.range(1.2, 2.2);
            shape.sharp = rolls.range(0.4, 0.9);
        }
        GlobeFamily::Eyeball => {
            shape.water = Some(0.0);
            water_share = Some([0.30, 0.20, 0.40, 0.26][style]);
            if has("twilight") {
                cover.green = 0.7;
                shape.trees = 0.35;
                cover.snow_line = rolls.range(0.9, 1.4);
            } else {
                cover.snow_line = rolls.range(0.03, 0.18);
                cover.sparkle = 0.6;
                cover.green = 0.35;
            }
        }
        GlobeFamily::City => {
            shape.flanks *= 0.4;
            shape.horizon *= 0.55;
            shape.hills = 0.05;
            shape.water = Some(-0.02);
            water_share = Some(0.12);
            shape.boulders = 0.0;
            cover.haze = rolls.range(1.3, 2.0);
            eye = rolls.range(0.28, 0.42);
        }
        GlobeFamily::GasGiant | GlobeFamily::IceGiant => {
            let look = look_of(profile, family == GlobeFamily::IceGiant);
            shape.deck = true;
            shape.water = None;
            shape.town = None;
            let warm = look.heat * 0.6;
            cover.tints.ground = hex(look.zones[0]).lerp(Vec3::splat(0.85), 0.08 * (1.0 - warm));
            cover.tints.pale = hex(look.zones[2]).lerp(Vec3::splat(0.95), 0.18 * (1.0 - warm));
            cover.lava = look.heat;
            cover.haze = 0.55;
            weather.cover = rolls.range(0.0, 0.18);
            weather.veil = rolls.range(0.35, 0.75);
            weather.base = 5.0;
            weather.thickness = 1.6;
            weather.colour = cover.tints.pale;
            eye = rolls.range(1.0, 1.9);
        }
    }
    if !spec.air.is_visible() || spec.air.rayleigh.z * spec.air.scale_height < 0.012 {
        weather.cover = weather.cover.min(0.10);
    }
    if !spec.air.is_visible() {
        weather.cover = 0.0;
        weather.veil = 0.0;
    }

    let breathable = matches!(
        family,
        GlobeFamily::Temperate | GlobeFamily::Ocean | GlobeFamily::Eyeball | GlobeFamily::City
    );
    if family == GlobeFamily::City {
        shape.town = Some(Town {
            x: 0.0,
            z: 9.0,
            radius: 60.0,
            tallest: rolls.range(0.75, 1.25),
            filled: 0.93,
            domes: false,
            level: 0.0,
            quarter: 0.0,
        });
    } else if !shape.deck {
        // Full-grown, also where nothing stands yet: the view is composed for
        // it, so that building never moves the land or the sun.
        let side = if rolls.pick(2) == 0 { 1.0 } else { -1.0 };
        let z = rolls.range(2.1, 3.0);
        shape.town = Some(
            Town {
                x: side * z * rolls.range(0.14, 0.34),
                z,
                radius: 0.0,
                tallest: 0.0,
                filled: 0.0,
                domes: !breathable,
                level: 0.0,
                quarter: 0.0,
            }
            .grown_to(MAX_DEVELOPMENT),
        );
    }

    // Mostly a low sun from the side, which models the ground best. Now and
    // then it stands in the picture.
    let side = if rolls.pick(2) == 0 { 1.0 } else { -1.0 };
    let (sun_side, sun_lift) = if rolls.range(0.0, 1.0) < 0.30 {
        (side * rolls.range(22.0, 37.0), rolls.range(6.0, 13.0))
    } else {
        (side * rolls.range(58.0, 122.0), rolls.range(11.0, 34.0))
    };
    Scene {
        shape,
        cover,
        weather,
        eye,
        sun_side,
        sun_lift: if family == GlobeFamily::Eyeball {
            3.0
        } else {
            sun_lift
        },
        water_share,
    }
}
