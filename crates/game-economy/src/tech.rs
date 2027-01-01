//! Buildings, technologies, their costs and the whole prerequisite tree.
//!
//! Sources: `specification/spec-moon-mechanics.md` for the lunar base, sensor
//! phalanx and jump gate; otherwise the OGame values, compared with the
//! `alaingilbert/ogame` client library and the `2Moons` install data (see
//! [`crate::units`]). Unknown names and impossible levels are errors.

use std::fmt;

use serde::{Deserialize, Serialize};

use Requirement::{Building as NeedsBuilding, Technology as NeedsTechnology};

/// Why a rules lookup failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RulesError {
    UnknownUnit(String),
    UnknownBuilding(String),
    UnknownTechnology(String),
    /// Levels start at 1.
    InvalidLevel(i32),
    /// The amount does not fit in the database's 64-bit columns.
    Overflow,
}

impl fmt::Display for RulesError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnknownUnit(name) => write!(f, "unknown unit: {name}"),
            Self::UnknownBuilding(name) => write!(f, "unknown building: {name}"),
            Self::UnknownTechnology(name) => write!(f, "unknown technology: {name}"),
            Self::InvalidLevel(level) => write!(f, "invalid level: {level}"),
            Self::Overflow => f.write_str("amount exceeds supported limits"),
        }
    }
}

impl std::error::Error for RulesError {}

/// An exact price. `energy` must be available but is not spent.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Cost {
    pub metal: i64,
    pub crystal: i64,
    pub deuterium: i64,
    pub energy: i64,
}

impl Cost {
    pub const fn new(metal: i64, crystal: i64, deuterium: i64) -> Self {
        Self {
            metal,
            crystal,
            deuterium,
            energy: 0,
        }
    }

    const fn with_energy(self, energy: i64) -> Self {
        Self { energy, ..self }
    }

    /// Price of `quantity` items. A negative quantity is an error.
    pub fn times(self, quantity: i64) -> Result<Self, RulesError> {
        if quantity < 0 {
            return Err(RulesError::Overflow);
        }
        let scale = |value: i64| value.checked_mul(quantity).ok_or(RulesError::Overflow);
        Ok(Self {
            metal: scale(self.metal)?,
            crystal: scale(self.crystal)?,
            deuterium: scale(self.deuterium)?,
            energy: scale(self.energy)?,
        })
    }
}

/// Where something is built.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Location {
    Planet,
    Moon,
}

macro_rules! names {
    ($(#[$doc:meta])* $name:ident { $($variant:ident => $key:literal),+ $(,)? }) => {
        $(#[$doc])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
        #[serde(rename_all = "snake_case")]
        pub enum $name { $($variant),+ }

        impl $name {
            pub const ALL: &'static [$name] = &[$($name::$variant),+];

            /// Stable identifier, as used by the API and queue rows.
            pub const fn key(self) -> &'static str {
                match self { $($name::$variant => $key),+ }
            }

            fn from_key(key: &str) -> Option<Self> {
                match key { $($key => Some(Self::$variant),)+ _ => None }
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(self.key())
            }
        }
    };
}

names! {
    /// Every building, on planets and moons.
    Building {
        MetalMine => "metal_mine",
        CrystalMine => "crystal_mine",
        DeuteriumSynthesizer => "deuterium_synthesizer",
        SolarPlant => "solar_plant",
        FusionReactor => "fusion_reactor",
        MetalStorage => "metal_storage",
        CrystalStorage => "crystal_storage",
        DeuteriumTank => "deuterium_tank",
        RoboticsFactory => "robotics_factory",
        Shipyard => "shipyard",
        ResearchLab => "research_lab",
        NaniteFactory => "nanite_factory",
        Terraformer => "terraformer",
        MissileSilo => "missile_silo",
        AllianceDepot => "alliance_depot",
        SpaceDock => "space_dock",
        LunarBase => "lunar_base",
        SensorPhalanx => "sensor_phalanx",
        JumpGate => "jump_gate",
    }
}

names! {
    /// Every technology.
    Technology {
        EnergyTechnology => "energy_technology",
        LaserTechnology => "laser_technology",
        IonTechnology => "ion_technology",
        HyperspaceTechnology => "hyperspace_technology",
        PlasmaTechnology => "plasma_technology",
        CombustionDrive => "combustion_drive",
        ImpulseDrive => "impulse_drive",
        HyperspaceDrive => "hyperspace_drive",
        EspionageTechnology => "espionage_technology",
        ComputerTechnology => "computer_technology",
        Astrophysics => "astrophysics",
        IntergalacticResearchNetwork => "intergalactic_research_network",
        GravitonTechnology => "graviton_technology",
        WeaponsTechnology => "weapons_technology",
        ShieldingTechnology => "shielding_technology",
        ArmourTechnology => "armour_technology",
    }
}

/// A prerequisite: a building on the same planet or moon, or a technology.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Requirement {
    Building(Building, i32),
    Technology(Technology, i32),
}

impl fmt::Display for Requirement {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Building(building, level) => write!(f, "{building} level {level}"),
            Self::Technology(technology, level) => write!(f, "{technology} level {level}"),
        }
    }
}

/// The requirements that the given levels do not meet, in table order.
pub fn missing_requirements(
    requirements: &[Requirement],
    building_level: impl Fn(Building) -> i32,
    technology_level: impl Fn(Technology) -> i32,
) -> Vec<Requirement> {
    requirements
        .iter()
        .copied()
        .filter(|requirement| match *requirement {
            Requirement::Building(building, level) => building_level(building) < level,
            Requirement::Technology(technology, level) => technology_level(technology) < level,
        })
        .collect()
}

// A UTF-8 byte outside ASCII can never be part of a recognized name.
// Compare catalogue keys lazily so fallback spellings allocate only the
// input token, not another String for every candidate in the table.
pub(crate) fn normalized(name: &str) -> impl Iterator<Item = u8> + '_ {
    name.bytes()
        .filter(u8::is_ascii_alphanumeric)
        .map(|byte| byte.to_ascii_lowercase())
}

pub(crate) fn token(name: &str) -> String {
    normalized(name).map(char::from).collect()
}

/// `base * factor^(level - 1)`, rounded down. Energy has its own factor.
fn cost_at(base: Cost, factor: f64, energy_factor: f64, level: i32) -> Result<Cost, RulesError> {
    if level < 1 {
        return Err(RulesError::InvalidLevel(level));
    }
    let scale = |amount: i64, factor: f64| {
        let value = (amount as f64 * factor.powi(level - 1)).floor();
        // `i64::MAX as f64` rounds up to 2^63, hence the strict comparison.
        // An infinite factor times a zero amount is NaN; that amount is 0.
        if amount == 0 {
            Ok(0)
        } else if value < i64::MAX as f64 {
            Ok(value as i64)
        } else {
            Err(RulesError::Overflow)
        }
    };
    Ok(Cost {
        metal: scale(base.metal, factor)?,
        crystal: scale(base.crystal, factor)?,
        deuterium: scale(base.deuterium, factor)?,
        energy: scale(base.energy, energy_factor)?,
    })
}

impl Building {
    /// Look a building up by name in any common spelling.
    pub fn parse(name: &str) -> Result<Building, RulesError> {
        if let Some(building) = Self::from_key(name) {
            return Ok(building);
        }
        let token = token(name);
        Building::ALL
            .iter()
            .copied()
            .find(|building| normalized(building.key()).eq(token.bytes()))
            .ok_or_else(|| RulesError::UnknownBuilding(name.to_string()))
    }

    /// Column that stores the level in `planets` or `moons`, or `None` if the
    /// building cannot stand there. A missile silo is not allowed on a moon
    /// (D10, spec 4.6 variant A).
    pub const fn column(self, location: Location) -> Option<&'static str> {
        match (location, self) {
            (Location::Moon, Self::RoboticsFactory) => Some("moon_robotics_factory"),
            (Location::Moon, Self::Shipyard) => Some("moon_shipyard"),
            (Location::Moon, Self::NaniteFactory) => Some("moon_nanite_factory"),
            (Location::Moon, Self::LunarBase | Self::SensorPhalanx | Self::JumpGate) => {
                Some(self.key())
            }
            (Location::Moon, _) => None,
            (Location::Planet, Self::LunarBase | Self::SensorPhalanx | Self::JumpGate) => None,
            (Location::Planet, _) => Some(self.key()),
        }
    }

    pub const fn allowed_on(self, location: Location) -> bool {
        self.column(location).is_some()
    }

    /// Price of building `level`.
    pub fn cost(self, level: i32) -> Result<Cost, RulesError> {
        let (base, factor) = match self {
            Self::MetalMine => (Cost::new(60, 15, 0), 1.5),
            Self::CrystalMine => (Cost::new(48, 24, 0), 1.6),
            Self::DeuteriumSynthesizer => (Cost::new(225, 75, 0), 1.5),
            Self::SolarPlant => (Cost::new(75, 30, 0), 1.5),
            Self::FusionReactor => (Cost::new(900, 360, 180), 1.8),
            Self::MetalStorage => (Cost::new(1_000, 0, 0), 2.0),
            Self::CrystalStorage => (Cost::new(1_000, 500, 0), 2.0),
            Self::DeuteriumTank => (Cost::new(1_000, 1_000, 0), 2.0),
            Self::RoboticsFactory => (Cost::new(400, 120, 200), 2.0),
            Self::Shipyard => (Cost::new(400, 200, 100), 2.0),
            Self::ResearchLab => (Cost::new(200, 400, 200), 2.0),
            Self::NaniteFactory => (Cost::new(1_000_000, 500_000, 100_000), 2.0),
            Self::Terraformer => (Cost::new(0, 50_000, 100_000).with_energy(1_000), 2.0),
            Self::MissileSilo => (Cost::new(20_000, 20_000, 1_000), 2.0),
            Self::AllianceDepot => (Cost::new(20_000, 40_000, 0), 2.0),
            Self::SpaceDock => (Cost::new(200, 0, 50).with_energy(50), 5.0),
            // Moon spec 4.1 and 12. OGame also asks 20,000 deuterium for the
            // lunar base; the specification says none (D5).
            Self::LunarBase => (Cost::new(20_000, 40_000, 0), 2.0),
            Self::SensorPhalanx => (Cost::new(20_000, 40_000, 20_000), 2.0),
            Self::JumpGate => (Cost::new(2_000_000, 4_000_000, 2_000_000), 2.0),
        };
        // The space dock's energy grows more slowly than its price.
        let energy_factor = if self == Self::SpaceDock { 2.5 } else { factor };
        cost_at(base, factor, energy_factor, level)
    }

    pub const fn requirements(self) -> &'static [Requirement] {
        match self {
            Self::FusionReactor => &[
                NeedsBuilding(Building::DeuteriumSynthesizer, 5),
                NeedsTechnology(Technology::EnergyTechnology, 3),
            ],
            Self::Shipyard => &[NeedsBuilding(Building::RoboticsFactory, 2)],
            Self::NaniteFactory => &[
                NeedsBuilding(Building::RoboticsFactory, 10),
                NeedsTechnology(Technology::ComputerTechnology, 10),
            ],
            Self::Terraformer => &[
                NeedsBuilding(Building::NaniteFactory, 1),
                NeedsTechnology(Technology::EnergyTechnology, 12),
            ],
            Self::MissileSilo => &[NeedsBuilding(Building::Shipyard, 1)],
            Self::SpaceDock => &[NeedsBuilding(Building::Shipyard, 2)],
            // Moon spec 4.2, 4.3 and 11. Stricter than OGame, which asks
            // neither computer technology nor a shipyard.
            Self::SensorPhalanx => &[
                NeedsBuilding(Building::LunarBase, 1),
                NeedsTechnology(Technology::ComputerTechnology, 8),
            ],
            Self::JumpGate => &[
                NeedsBuilding(Building::LunarBase, 1),
                NeedsBuilding(Building::Shipyard, 1),
                NeedsTechnology(Technology::HyperspaceTechnology, 7),
            ],
            Self::MetalMine
            | Self::CrystalMine
            | Self::DeuteriumSynthesizer
            | Self::SolarPlant
            | Self::MetalStorage
            | Self::CrystalStorage
            | Self::DeuteriumTank
            | Self::RoboticsFactory
            | Self::ResearchLab
            | Self::AllianceDepot
            | Self::LunarBase => &[],
        }
    }
}

impl Technology {
    /// Look a technology up by name in any common spelling, including the
    /// short `..._tech` form and American `armor`.
    pub fn parse(name: &str) -> Result<Technology, RulesError> {
        if let Some(technology) = Self::from_key(name) {
            return Ok(technology);
        }
        let mut token = token(name);
        match token.as_str() {
            "armortechnology" | "armortech" => return Ok(Self::ArmourTechnology),
            "igrn" => return Ok(Self::IntergalacticResearchNetwork),
            other if other.ends_with("tech") => token.push_str("nology"),
            _ => {}
        }
        Technology::ALL
            .iter()
            .copied()
            .find(|technology| normalized(technology.key()).eq(token.bytes()))
            .ok_or_else(|| RulesError::UnknownTechnology(name.to_string()))
    }

    /// Column of the `research` table.
    pub const fn column(self) -> &'static str {
        match self {
            Self::ArmourTechnology => "armor_technology",
            other => other.key(),
        }
    }

    /// Price of researching `level`.
    pub fn cost(self, level: i32) -> Result<Cost, RulesError> {
        let (base, factor) = match self {
            Self::EnergyTechnology => (Cost::new(0, 800, 400), 2.0),
            Self::LaserTechnology => (Cost::new(200, 100, 0), 2.0),
            Self::IonTechnology => (Cost::new(1_000, 300, 100), 2.0),
            Self::HyperspaceTechnology => (Cost::new(0, 4_000, 2_000), 2.0),
            Self::PlasmaTechnology => (Cost::new(2_000, 4_000, 1_000), 2.0),
            Self::CombustionDrive => (Cost::new(400, 0, 600), 2.0),
            Self::ImpulseDrive => (Cost::new(2_000, 4_000, 600), 2.0),
            Self::HyperspaceDrive => (Cost::new(10_000, 20_000, 6_000), 2.0),
            Self::EspionageTechnology => (Cost::new(200, 1_000, 200), 2.0),
            Self::ComputerTechnology => (Cost::new(0, 400, 600), 2.0),
            Self::Astrophysics => (Cost::new(4_000, 8_000, 4_000), 1.75),
            Self::IntergalacticResearchNetwork => (Cost::new(240_000, 400_000, 160_000), 2.0),
            // Energy only, tripling per level in both sources.
            Self::GravitonTechnology => (Cost::new(0, 0, 0).with_energy(300_000), 3.0),
            Self::WeaponsTechnology => (Cost::new(800, 200, 0), 2.0),
            Self::ShieldingTechnology => (Cost::new(200, 600, 0), 2.0),
            Self::ArmourTechnology => (Cost::new(1_000, 0, 0), 2.0),
        };
        cost_at(base, factor, factor, level)
    }

    pub const fn requirements(self) -> &'static [Requirement] {
        use Building::ResearchLab;
        match self {
            Self::EnergyTechnology | Self::ComputerTechnology => &[NeedsBuilding(ResearchLab, 1)],
            Self::LaserTechnology => &[
                NeedsBuilding(ResearchLab, 1),
                NeedsTechnology(Technology::EnergyTechnology, 2),
            ],
            Self::IonTechnology => &[
                NeedsBuilding(ResearchLab, 4),
                NeedsTechnology(Technology::EnergyTechnology, 4),
                NeedsTechnology(Technology::LaserTechnology, 5),
            ],
            Self::HyperspaceTechnology => &[
                NeedsBuilding(ResearchLab, 7),
                NeedsTechnology(Technology::EnergyTechnology, 5),
                NeedsTechnology(Technology::ShieldingTechnology, 5),
            ],
            // Laboratory level 4; 2Moons asks for 5.
            Self::PlasmaTechnology => &[
                NeedsBuilding(ResearchLab, 4),
                NeedsTechnology(Technology::EnergyTechnology, 8),
                NeedsTechnology(Technology::LaserTechnology, 10),
                NeedsTechnology(Technology::IonTechnology, 5),
            ],
            Self::CombustionDrive => &[
                NeedsBuilding(ResearchLab, 1),
                NeedsTechnology(Technology::EnergyTechnology, 1),
            ],
            Self::ImpulseDrive => &[
                NeedsBuilding(ResearchLab, 2),
                NeedsTechnology(Technology::EnergyTechnology, 1),
            ],
            Self::HyperspaceDrive => &[
                NeedsBuilding(ResearchLab, 7),
                NeedsTechnology(Technology::HyperspaceTechnology, 3),
            ],
            Self::EspionageTechnology => &[NeedsBuilding(ResearchLab, 3)],
            // Espionage level 4; 2Moons asks for 3.
            Self::Astrophysics => &[
                NeedsBuilding(ResearchLab, 3),
                NeedsTechnology(Technology::EspionageTechnology, 4),
                NeedsTechnology(Technology::ImpulseDrive, 3),
            ],
            Self::IntergalacticResearchNetwork => &[
                NeedsBuilding(ResearchLab, 10),
                NeedsTechnology(Technology::ComputerTechnology, 8),
                NeedsTechnology(Technology::HyperspaceTechnology, 8),
            ],
            Self::GravitonTechnology => &[NeedsBuilding(ResearchLab, 12)],
            Self::WeaponsTechnology => &[NeedsBuilding(ResearchLab, 4)],
            Self::ShieldingTechnology => &[
                NeedsBuilding(ResearchLab, 6),
                NeedsTechnology(Technology::EnergyTechnology, 3),
            ],
            Self::ArmourTechnology => &[NeedsBuilding(ResearchLab, 2)],
        }
    }
}
