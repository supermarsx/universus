//! One module per group of planet families.
//!
//! To add a family: write a [`SurfaceModel`], describe its air, clouds and
//! exposure in a [`GlobeSpec`], and list its archetypes in
//! [`GlobeFamily::of`]. The pipeline does the relief shading, shadows, rings,
//! air and final grading. Its landscape goes into `vista::scenes`.

mod carbon;
mod city;
mod clouded;
mod desert;
mod eyeball;
pub(crate) mod giant;
mod ice;
mod lava;
mod rocky;
mod terrestrial;

use super::atmosphere::AtmosphereModel;
use super::clouds::CloudStyle;
use super::det::Det;
use super::noise::Lod;
use crate::math::Vec3;
use crate::PlanetVisualProfile;

/// Ground shape at one point, cached between the relief and shading passes.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Relief {
    /// Height used for normals and shadows, about `-1..1`.
    pub(crate) height: f32,
    /// Meaning is private to the family.
    pub(crate) channels: [f32; 4],
}

/// What the ground is made of at one point.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Material {
    pub(crate) albedo: Vec3,
    /// 1 on open water. Only water gets a sun glint.
    pub(crate) water: f32,
    /// Light the ground gives off by itself, such as lava.
    pub(crate) glow: Vec3,
}

impl Material {
    /// Dry ground that gives off no light.
    pub(crate) fn matte(albedo: Vec3) -> Self {
        Self {
            albedo,
            water: 0.0,
            glow: Vec3::ZERO,
        }
    }
}

impl GlobeSpec {
    /// 1 where nobody can live: open water, and on living worlds ice too.
    pub(crate) fn uninhabitable(&self, ground: &Material) -> f32 {
        if self.land_in_view.is_none() {
            return ground.water;
        }
        let pale = ground.albedo.x.min(ground.albedo.y).min(ground.albedo.z);
        ground.water.max(crate::math::smoothstep(0.45, 0.65, pale))
    }
}

pub(crate) trait SurfaceModel: Send + Sync {
    fn relief(&self, p: Vec3, lod: Lod) -> Relief;
    /// 1 on dry land. Only asked when [`GlobeSpec::land_in_view`] is set.
    fn land(&self, _p: Vec3, _lod: Lod) -> f32 {
        1.0
    }
    /// `slope` is the tilt of the ground: 0 is level, 1 is 45 degrees.
    fn material(&self, p: Vec3, relief: &Relief, slope: f32, lod: Lod) -> Material;
}

/// The colours a landscape on this planet is painted with, so that the view
/// from the ground belongs to the globe.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Tints {
    pub(crate) ground: Vec3,
    pub(crate) pale: Vec3,
    pub(crate) dark: Vec3,
    pub(crate) rock: Vec3,
    pub(crate) accent: Vec3,
    pub(crate) snow: Vec3,
    pub(crate) deep: Vec3,
    pub(crate) shelf: Vec3,
    pub(crate) plant: Vec3,
    pub(crate) grass: Vec3,
}

impl Tints {
    /// Bare ground in the given tints, without water or growth.
    pub(crate) fn bare(ground: Vec3, pale: Vec3, dark: Vec3, rock: Vec3, accent: Vec3) -> Self {
        Self {
            ground,
            pale,
            dark,
            rock,
            accent,
            snow: hex(0xECF1F6),
            deep: hex(0x0A2C4C),
            shelf: hex(0x2F8A96),
            plant: dark,
            grass: ground,
        }
    }
}

/// Everything the pipeline needs to draw a globe.
pub(crate) struct GlobeSpec {
    pub(crate) surface: Box<dyn SurfaceModel>,
    pub(crate) air: AtmosphereModel,
    pub(crate) clouds: CloudStyle,
    /// Height of `Relief::height == 1`, in planet radii.
    pub(crate) relief_scale: f32,
    pub(crate) exposure: f32,
    pub(crate) saturation: f32,
    /// 0 for matte ground, 1 for dust that stays bright towards the limb.
    pub(crate) regolith: f32,
    /// Share of cloudless land the portrait side should show, if it matters.
    pub(crate) land_in_view: Option<f32>,
    /// Whether there is ground or a deck to settle on.
    pub(crate) solid: bool,
    /// Whether a closed cloud deck hides the ground.
    pub(crate) veiled: bool,
    pub(crate) tints: Tints,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum GlobeFamily {
    Rocky,
    Moon,
    Temperate,
    Ocean,
    Desert,
    Ice,
    GasGiant,
    IceGiant,
    Lava,
    Sulfur,
    Clouded,
    Carbon,
    Exotic,
    Eyeball,
    City,
}

impl GlobeFamily {
    pub const ALL: [Self; 15] = [
        Self::Rocky,
        Self::Moon,
        Self::Temperate,
        Self::Ocean,
        Self::Desert,
        Self::Ice,
        Self::GasGiant,
        Self::IceGiant,
        Self::Lava,
        Self::Sulfur,
        Self::Clouded,
        Self::Carbon,
        Self::Exotic,
        Self::Eyeball,
        Self::City,
    ];

    pub const fn key(self) -> &'static str {
        match self {
            Self::Rocky => "rocky",
            Self::Moon => "moon",
            Self::Temperate => "temperate",
            Self::Ocean => "ocean",
            Self::Desert => "desert",
            Self::Ice => "ice",
            Self::GasGiant => "gas-giant",
            Self::IceGiant => "ice-giant",
            Self::Lava => "lava",
            Self::Sulfur => "sulfur",
            Self::Clouded => "clouded",
            Self::Carbon => "carbon",
            Self::Exotic => "exotic",
            Self::Eyeball => "eyeball",
            Self::City => "city",
        }
    }

    /// The family that draws a profile. Unknown archetypes are placed by their
    /// physical traits.
    pub fn of(profile: &PlanetVisualProfile) -> Self {
        let archetype = profile
            .archetype_key
            .strip_prefix("catalog.archetype.")
            .unwrap_or(&profile.archetype_key);
        match archetype {
            "barren-basalt" | "mercury-like" | "iron" | "proto-planet" | "chthonian" => Self::Rocky,
            "dwarf-asteroid-like" | "captured-moon" | "exomoon" => Self::Moon,
            "temperate-continents"
            | "earth-like"
            | "megacontinent"
            | "archipelago"
            | "low-water"
            | "ice-age"
            | "swamp-jungle"
            | "super-earth"
            | "temperate-super-earth"
            | "circumbinary"
            | "eccentric-season" => Self::Temperate,
            "global-ocean" | "ocean" | "water-steam-hycean" => Self::Ocean,
            "red-dune-desert" | "desert-dune" | "mars-like" | "post-apocalyptic" => Self::Desert,
            "cryogenic-ice"
            | "snowball"
            | "ice-shell"
            | "frozen-super-earth"
            | "europa-like-ice-ocean"
            | "enceladus-like-geyser-world"
            | "rogue"
            | "rogue-frozen" => Self::Ice,
            "banded-gas-giant"
            | "gas-giant"
            | "storm-gas-giant"
            | "hot-jupiter"
            | "hot-jupiter-clouds"
            | "cold-jupiter"
            | "cold-ammonia-jupiter"
            | "ammonia-storm-giant"
            | "saturn-like"
            | "saturn-ring-giant"
            | "sulfur-gas-world"
            | "sulfur-rain-gas-giant"
            | "diamond-rain-gas-giant"
            | "helium-giant"
            | "helium-cloud-giant"
            | "puffy-giant"
            | "puffy-haze-giant"
            | "gas-dwarf"
            | "rogue-gas-giant" => Self::GasGiant,
            "ice-giant"
            | "blue-ice-giant"
            | "methane-ice-giant"
            | "uranus-like-ice-giant"
            | "neptune-like-storm-giant"
            | "mini-neptune"
            | "sub-neptune"
            | "sub-neptune-haze"
            | "hot-neptune" => Self::IceGiant,
            "lava-magma" | "active-volcanic" | "sulfur-volcanic" => Self::Lava,
            "sulfur-io-like" => Self::Sulfur,
            "venus-like" | "acid-cloud" | "acid-sulfur-clouds" | "greenhouse"
            | "dense-atmosphere" => Self::Clouded,
            "carbon" | "carbon-diamond" | "diamond-carbon-world" => Self::Carbon,
            "ammonia-world" | "hydrocarbon-titan-like" => Self::Exotic,
            "tidally-locked-eyeball" | "twilight-belt" => Self::Eyeball,
            "rare-artificial" | "ecumenopolis" => Self::City,
            _ if profile.radius_km > 24_000 => Self::GasGiant,
            _ if profile.radius_km > 13_000 => Self::IceGiant,
            _ if profile.ocean_fraction > 0.85 => Self::Ocean,
            _ if profile.ocean_fraction > 0.15 => Self::Temperate,
            _ if profile.ice_fraction > 0.45 => Self::Ice,
            _ if profile.volcanic_activity > 0.7 => Self::Lava,
            _ if profile.atmosphere_density > 0.15 => Self::Desert,
            _ => Self::Rocky,
        }
    }

    pub(crate) fn spec(self, profile: &PlanetVisualProfile, sun: Vec3) -> GlobeSpec {
        match self {
            Self::Rocky => rocky::spec(profile),
            Self::Moon => rocky::moon(profile),
            Self::Temperate => terrestrial::temperate(profile),
            Self::Ocean => terrestrial::ocean(profile),
            Self::Desert => desert::spec(profile),
            Self::Ice => ice::spec(profile),
            Self::GasGiant => giant::gas(profile),
            Self::IceGiant => giant::icy(profile),
            Self::Lava => lava::lava(profile),
            Self::Sulfur => lava::sulfur(profile),
            Self::Clouded => clouded::spec(profile),
            Self::Carbon => carbon::spec(profile),
            Self::Exotic => terrestrial::exotic(profile),
            Self::Eyeball => eyeball::spec(profile, sun),
            Self::City => city::spec(profile),
        }
    }
}

/// An sRGB hex colour as linear light, so palettes stay readable.
pub(crate) fn hex(rgb: u32) -> Vec3 {
    let channel = |shift: u32| {
        let c = (rgb >> shift & 0xFF) as f32 / 255.0;
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).pow_det(2.4)
        }
    };
    Vec3::new(channel(16), channel(8), channel(0))
}
