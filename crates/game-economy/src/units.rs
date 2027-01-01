//! The single table of ships, defences and missiles.
//!
//! Every crate that needs a unit's cost, combat values, movement or
//! prerequisites reads it from here. An unknown name is an error: nothing in
//! this module falls back to zero or to an invented value.
//!
//! # Sources
//!
//! Salvager, Surveyor and Excavator use original Universus rules.
//! For the other units, the plan (decision D1) adopts
//! the well-known OGame values. Each group was compared with two independent
//! published implementations: the `alaingilbert/ogame` client library, which
//! tracks the live game, and the install data of the `2Moons` clone, which
//! preserves the older rules. Where they differ, the live value is used and the
//! difference is noted next to the entry. Units and rapid-fire entries that
//! this game does not have (crawler, reaper, pathfinder) are left out.

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::tech::{Building, Cost, Requirement, RulesError, Technology};

/// What a unit is, and therefore which rules apply to it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UnitClass {
    /// Fights, and leaves debris when destroyed.
    Ship,
    /// Fights, may be rebuilt after a battle, and leaves no debris (D4).
    Defence,
    /// Stored in the missile silo. Takes no part in fleet battles.
    Missile,
}

macro_rules! units {
    ($($variant:ident => $key:literal),+ $(,)?) => {
        /// Every ship, defence and missile in the game.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
        #[serde(rename_all = "snake_case")]
        pub enum Unit { $($variant),+ }

        impl Unit {
            /// All units, in table order.
            pub const ALL: &'static [Unit] = &[$(Unit::$variant),+];

            /// Stable identifier, equal to the database column name.
            pub const fn key(self) -> &'static str {
                match self { $(Unit::$variant => $key),+ }
            }

            fn from_key(key: &str) -> Option<Self> {
                match key { $($key => Some(Self::$variant),)+ _ => None }
            }
        }
    };
}

units! {
    SmallCargo => "small_cargo",
    LargeCargo => "large_cargo",
    LightFighter => "light_fighter",
    HeavyFighter => "heavy_fighter",
    Cruiser => "cruiser",
    Battleship => "battleship",
    Battlecruiser => "battlecruiser",
    Bomber => "bomber",
    Destroyer => "destroyer",
    Deathstar => "deathstar",
    Recycler => "recycler",
    EspionageProbe => "espionage_probe",
    ColonyShip => "colony_ship",
    SolarSatellite => "solar_satellite",
    Salvager => "salvager",
    Surveyor => "surveyor",
    Excavator => "excavator",
    RocketLauncher => "rocket_launcher",
    LightLaser => "light_laser",
    HeavyLaser => "heavy_laser",
    GaussCannon => "gauss_cannon",
    IonCannon => "ion_cannon",
    PlasmaTurret => "plasma_turret",
    SmallShieldDome => "small_shield_dome",
    LargeShieldDome => "large_shield_dome",
    AntiBallisticMissile => "anti_ballistic_missile",
    InterplanetaryMissile => "interplanetary_missile",
}

/// The three engine technologies.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Drive {
    Combustion,
    Impulse,
    Hyperspace,
}

impl Drive {
    /// Speed gained per research level, as a percentage of base speed.
    pub const fn percent_per_level(self) -> i64 {
        match self {
            Drive::Combustion => 10,
            Drive::Impulse => 20,
            Drive::Hyperspace => 30,
        }
    }

    pub const fn technology(self) -> Technology {
        match self {
            Drive::Combustion => Technology::CombustionDrive,
            Drive::Impulse => Technology::ImpulseDrive,
            Drive::Hyperspace => Technology::HyperspaceDrive,
        }
    }
}

/// One engine a ship can use, available from `min_level` of its technology.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Engine {
    pub drive: Drive,
    pub min_level: i32,
    /// Speed before research bonuses.
    pub base_speed: i64,
    /// Deuterium consumption figure used by the flight formula.
    pub fuel: i64,
}

/// One row of the unit table.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct UnitSpec {
    pub unit: Unit,
    pub class: UnitClass,
    /// Cost of one unit.
    pub cost: Cost,
    /// Structural integrity. Combat uses a tenth of it; see [`UnitSpec::hull`].
    pub structure: i64,
    pub shield: f64,
    pub weapon: f64,
    pub cargo: i64,
    /// The first entry is the original engine; later ones are upgrades.
    /// Empty for anything that cannot fly.
    pub engines: &'static [Engine],
    /// `(target, n)`: after hitting `target` the unit fires again with
    /// probability `(n - 1) / n`.
    pub rapid_fire: &'static [(Unit, u32)],
    pub requirements: &'static [Requirement],
    /// Most units of this type one planet or moon can hold, if limited.
    pub max_per_location: Option<i64>,
}

impl UnitSpec {
    /// Hull points at armour level 0: a tenth of structural integrity.
    pub fn hull(&self) -> f64 {
        self.structure as f64 / 10.0
    }

    /// Whether the unit can be part of a moving fleet.
    pub fn is_mobile(&self) -> bool {
        !self.engines.is_empty()
    }

    /// Whether the unit takes part in fleet battles.
    pub fn fights(&self) -> bool {
        self.class != UnitClass::Missile
    }

    /// Whether destroyed units of this type create debris. Ships only (D4).
    pub fn leaves_debris(&self) -> bool {
        self.class == UnitClass::Ship
    }

    /// Rapid-fire value against `target`. 1 means no extra shots.
    pub fn rapid_fire_against(&self, target: Unit) -> u32 {
        self.rapid_fire
            .iter()
            .find(|(unit, _)| *unit == target)
            .map_or(1, |(_, shots)| *shots)
    }
}

impl Unit {
    /// Look a unit up by name. `small_cargo`, `smallCargo`, `SmallCargo` and
    /// `Small Cargo` are the same unit; anything unlisted is an error.
    pub fn parse(name: &str) -> Result<Unit, RulesError> {
        if let Some(unit) = Self::from_key(name) {
            return Ok(unit);
        }
        let token = crate::tech::token(name);
        let token = match token.as_str() {
            "abm" | "antiballisticmissiles" => "antiballisticmissile",
            "ipm" | "interplanetarymissiles" => "interplanetarymissile",
            "smallcargovessel" => "smallcargo",
            "largecargovessel" => "largecargo",
            other => other,
        };
        Unit::ALL
            .iter()
            .copied()
            .find(|unit| crate::tech::normalized(unit.key()).eq(token.bytes()))
            .ok_or_else(|| RulesError::UnknownUnit(name.to_string()))
    }

    /// All units of one class, in table order.
    pub fn of_class(class: UnitClass) -> impl Iterator<Item = Unit> {
        Unit::ALL
            .iter()
            .copied()
            .filter(move |unit| unit.spec().class == class)
    }

    pub fn class(self) -> UnitClass {
        self.spec().class
    }

    /// The unit's row in the table.
    pub fn spec(self) -> &'static UnitSpec {
        // The table is in enum order; `table_is_in_enum_order` guards that.
        &UNITS[self as usize]
    }
}

impl fmt::Display for Unit {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.key())
    }
}

impl std::str::FromStr for Unit {
    type Err = RulesError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        Unit::parse(value)
    }
}

/// Look up a unit's row by name.
pub fn unit_spec(name: &str) -> Result<&'static UnitSpec, RulesError> {
    Unit::parse(name).map(Unit::spec)
}

const fn building(building: Building, level: i32) -> Requirement {
    Requirement::Building(building, level)
}

const fn tech(technology: Technology, level: i32) -> Requirement {
    Requirement::Technology(technology, level)
}

const fn engine(drive: Drive, min_level: i32, base_speed: i64, fuel: i64) -> Engine {
    Engine {
        drive,
        min_level,
        base_speed,
        fuel,
    }
}

/// Every flying ship except the deathstar shares these two entries.
const PROBES_AND_SATELLITES: &[(Unit, u32)] =
    &[(Unit::EspionageProbe, 5), (Unit::SolarSatellite, 5)];

const UNITS: &[UnitSpec] = &[
    // --- Civil and combat ships -------------------------------------------
    // Costs, structure, shield, weapon, cargo, speed and requirements agree in
    // both sources unless a row says otherwise. Engine upgrades: small cargo at
    // impulse 5 and bomber at hyperspace 8 are in both; the recycler's two
    // upgrades exist only in the live game.
    UnitSpec {
        unit: Unit::SmallCargo,
        class: UnitClass::Ship,
        cost: Cost::new(2_000, 2_000, 0),
        structure: 4_000,
        shield: 10.0,
        weapon: 5.0,
        cargo: 5_000,
        engines: &[
            engine(Drive::Combustion, 0, 5_000, 10),
            engine(Drive::Impulse, 5, 10_000, 20),
        ],
        rapid_fire: PROBES_AND_SATELLITES,
        requirements: &[
            building(Building::Shipyard, 2),
            tech(Technology::CombustionDrive, 2),
        ],
        max_per_location: None,
    },
    UnitSpec {
        unit: Unit::LargeCargo,
        class: UnitClass::Ship,
        cost: Cost::new(6_000, 6_000, 0),
        structure: 12_000,
        shield: 25.0,
        weapon: 5.0,
        cargo: 25_000,
        engines: &[engine(Drive::Combustion, 0, 7_500, 50)],
        rapid_fire: PROBES_AND_SATELLITES,
        requirements: &[
            building(Building::Shipyard, 4),
            tech(Technology::CombustionDrive, 6),
        ],
        max_per_location: None,
    },
    UnitSpec {
        unit: Unit::LightFighter,
        class: UnitClass::Ship,
        cost: Cost::new(3_000, 1_000, 0),
        structure: 4_000,
        shield: 10.0,
        weapon: 50.0,
        cargo: 50,
        engines: &[engine(Drive::Combustion, 0, 12_500, 20)],
        rapid_fire: PROBES_AND_SATELLITES,
        requirements: &[
            building(Building::Shipyard, 1),
            tech(Technology::CombustionDrive, 1),
        ],
        max_per_location: None,
    },
    UnitSpec {
        unit: Unit::HeavyFighter,
        class: UnitClass::Ship,
        cost: Cost::new(6_000, 4_000, 0),
        structure: 10_000,
        shield: 25.0,
        weapon: 150.0,
        cargo: 100,
        engines: &[engine(Drive::Impulse, 0, 10_000, 75)],
        rapid_fire: &[
            (Unit::EspionageProbe, 5),
            (Unit::SolarSatellite, 5),
            (Unit::SmallCargo, 3),
        ],
        requirements: &[
            building(Building::Shipyard, 3),
            tech(Technology::ArmourTechnology, 2),
            tech(Technology::ImpulseDrive, 2),
        ],
        max_per_location: None,
    },
    UnitSpec {
        unit: Unit::Cruiser,
        class: UnitClass::Ship,
        cost: Cost::new(20_000, 7_000, 2_000),
        structure: 27_000,
        shield: 50.0,
        weapon: 400.0,
        cargo: 800,
        engines: &[engine(Drive::Impulse, 0, 15_000, 300)],
        rapid_fire: &[
            (Unit::EspionageProbe, 5),
            (Unit::SolarSatellite, 5),
            (Unit::LightFighter, 6),
            (Unit::RocketLauncher, 10),
        ],
        requirements: &[
            building(Building::Shipyard, 5),
            tech(Technology::ImpulseDrive, 4),
            tech(Technology::IonTechnology, 2),
        ],
        max_per_location: None,
    },
    // Fuel: 500 in the live game, 250 in 2Moons.
    UnitSpec {
        unit: Unit::Battleship,
        class: UnitClass::Ship,
        cost: Cost::new(45_000, 15_000, 0),
        structure: 60_000,
        shield: 200.0,
        weapon: 1_000.0,
        cargo: 1_500,
        engines: &[engine(Drive::Hyperspace, 0, 10_000, 500)],
        rapid_fire: PROBES_AND_SATELLITES,
        requirements: &[
            building(Building::Shipyard, 7),
            tech(Technology::HyperspaceDrive, 4),
        ],
        max_per_location: None,
    },
    UnitSpec {
        unit: Unit::Battlecruiser,
        class: UnitClass::Ship,
        cost: Cost::new(30_000, 40_000, 15_000),
        structure: 70_000,
        shield: 400.0,
        weapon: 700.0,
        cargo: 750,
        engines: &[engine(Drive::Hyperspace, 0, 10_000, 250)],
        rapid_fire: &[
            (Unit::EspionageProbe, 5),
            (Unit::SolarSatellite, 5),
            (Unit::SmallCargo, 3),
            (Unit::LargeCargo, 3),
            (Unit::HeavyFighter, 4),
            (Unit::Cruiser, 4),
            (Unit::Battleship, 7),
        ],
        requirements: &[
            building(Building::Shipyard, 8),
            tech(Technology::HyperspaceTechnology, 5),
            tech(Technology::HyperspaceDrive, 5),
            tech(Technology::LaserTechnology, 12),
        ],
        max_per_location: None,
    },
    // Fuel: 700 in the live game, 1,000 in 2Moons.
    UnitSpec {
        unit: Unit::Bomber,
        class: UnitClass::Ship,
        cost: Cost::new(50_000, 25_000, 15_000),
        structure: 75_000,
        shield: 500.0,
        weapon: 1_000.0,
        cargo: 500,
        engines: &[
            engine(Drive::Impulse, 0, 4_000, 700),
            engine(Drive::Hyperspace, 8, 5_000, 700),
        ],
        rapid_fire: &[
            (Unit::EspionageProbe, 5),
            (Unit::SolarSatellite, 5),
            (Unit::RocketLauncher, 20),
            (Unit::LightLaser, 20),
            (Unit::HeavyLaser, 10),
            (Unit::IonCannon, 10),
        ],
        requirements: &[
            building(Building::Shipyard, 8),
            tech(Technology::ImpulseDrive, 6),
            tech(Technology::PlasmaTechnology, 5),
        ],
        max_per_location: None,
    },
    UnitSpec {
        unit: Unit::Destroyer,
        class: UnitClass::Ship,
        cost: Cost::new(60_000, 50_000, 15_000),
        structure: 110_000,
        shield: 500.0,
        weapon: 2_000.0,
        cargo: 2_000,
        engines: &[engine(Drive::Hyperspace, 0, 5_000, 1_000)],
        rapid_fire: &[
            (Unit::EspionageProbe, 5),
            (Unit::SolarSatellite, 5),
            (Unit::LightLaser, 10),
            (Unit::Battlecruiser, 2),
        ],
        requirements: &[
            building(Building::Shipyard, 9),
            tech(Technology::HyperspaceTechnology, 5),
            tech(Technology::HyperspaceDrive, 6),
        ],
        max_per_location: None,
    },
    // Speed: 100 in the live game, 200 in 2Moons. Hyperspace drive 6 and
    // shipyard 12 come from spec-moon-mechanics.md section 11, which outranks
    // the convention (D2); both sources ask for hyperspace drive 7.
    UnitSpec {
        unit: Unit::Deathstar,
        class: UnitClass::Ship,
        cost: Cost::new(5_000_000, 4_000_000, 1_000_000),
        structure: 9_000_000,
        shield: 50_000.0,
        weapon: 200_000.0,
        cargo: 1_000_000,
        engines: &[engine(Drive::Hyperspace, 0, 100, 1)],
        rapid_fire: &[
            (Unit::EspionageProbe, 1_250),
            (Unit::SolarSatellite, 1_250),
            (Unit::SmallCargo, 250),
            (Unit::LargeCargo, 250),
            (Unit::ColonyShip, 250),
            (Unit::Recycler, 250),
            (Unit::Salvager, 8),
            (Unit::Surveyor, 60),
            (Unit::Excavator, 300),
            (Unit::LightFighter, 200),
            (Unit::HeavyFighter, 100),
            (Unit::Cruiser, 33),
            (Unit::Battleship, 30),
            (Unit::Bomber, 25),
            (Unit::Battlecruiser, 15),
            (Unit::Destroyer, 5),
            (Unit::RocketLauncher, 200),
            (Unit::LightLaser, 200),
            (Unit::HeavyLaser, 100),
            (Unit::IonCannon, 100),
            (Unit::GaussCannon, 50),
        ],
        requirements: &[
            building(Building::Shipyard, 12),
            tech(Technology::HyperspaceTechnology, 6),
            tech(Technology::HyperspaceDrive, 6),
            tech(Technology::GravitonTechnology, 1),
        ],
        max_per_location: None,
    },
    UnitSpec {
        unit: Unit::Recycler,
        class: UnitClass::Ship,
        cost: Cost::new(10_000, 6_000, 2_000),
        structure: 16_000,
        shield: 10.0,
        weapon: 1.0,
        cargo: 20_000,
        engines: &[
            engine(Drive::Combustion, 0, 2_000, 300),
            engine(Drive::Impulse, 17, 4_000, 600),
            engine(Drive::Hyperspace, 15, 6_000, 900),
        ],
        rapid_fire: PROBES_AND_SATELLITES,
        requirements: &[
            building(Building::Shipyard, 4),
            tech(Technology::CombustionDrive, 6),
            tech(Technology::ShieldingTechnology, 2),
        ],
        max_per_location: None,
    },
    // Cargo: the data sheet says 5, but the live game treats it as 0 unless a
    // universe allows probe raids. 0 is kept, because near-instant probes with
    // a hold would replace cargo ships.
    UnitSpec {
        unit: Unit::EspionageProbe,
        class: UnitClass::Ship,
        cost: Cost::new(0, 1_000, 0),
        structure: 1_000,
        shield: 0.01,
        weapon: 0.01,
        cargo: 0,
        engines: &[engine(Drive::Combustion, 0, 100_000_000, 1)],
        rapid_fire: &[],
        requirements: &[
            building(Building::Shipyard, 3),
            tech(Technology::CombustionDrive, 3),
            tech(Technology::EspionageTechnology, 2),
        ],
        max_per_location: None,
    },
    UnitSpec {
        unit: Unit::ColonyShip,
        class: UnitClass::Ship,
        cost: Cost::new(10_000, 20_000, 10_000),
        structure: 30_000,
        shield: 100.0,
        weapon: 50.0,
        cargo: 7_500,
        engines: &[engine(Drive::Impulse, 0, 2_500, 1_000)],
        rapid_fire: PROBES_AND_SATELLITES,
        requirements: &[
            building(Building::Shipyard, 4),
            tech(Technology::ImpulseDrive, 3),
        ],
        max_per_location: None,
    },
    // Fights from orbit but cannot fly. 2Moons gives it no shield or weapon.
    UnitSpec {
        unit: Unit::SolarSatellite,
        class: UnitClass::Ship,
        cost: Cost::new(0, 2_000, 500),
        structure: 2_000,
        shield: 1.0,
        weapon: 1.0,
        cargo: 0,
        engines: &[],
        rapid_fire: &[],
        requirements: &[building(Building::Shipyard, 1)],
        max_per_location: None,
    },
    // Universus designs. Each trades efficiency in a general role for a
    // specialty: recovery under fire, fast exploration or local mining.
    UnitSpec {
        unit: Unit::Salvager,
        class: UnitClass::Ship,
        cost: Cost::new(65_000, 35_000, 18_000),
        structure: 100_000,
        shield: 380.0,
        weapon: 1_450.0,
        cargo: 12_000,
        engines: &[engine(Drive::Hyperspace, 0, 6_500, 780)],
        rapid_fire: PROBES_AND_SATELLITES,
        requirements: &[
            building(Building::Shipyard, 10),
            tech(Technology::HyperspaceDrive, 6),
            tech(Technology::ArmourTechnology, 8),
        ],
        max_per_location: None,
    },
    UnitSpec {
        unit: Unit::Surveyor,
        class: UnitClass::Ship,
        cost: Cost::new(8_000, 13_000, 4_000),
        structure: 21_000,
        shield: 90.0,
        weapon: 160.0,
        cargo: 6_500,
        engines: &[engine(Drive::Impulse, 0, 18_000, 130)],
        rapid_fire: PROBES_AND_SATELLITES,
        requirements: &[
            building(Building::Shipyard, 6),
            tech(Technology::ImpulseDrive, 5),
            tech(Technology::Astrophysics, 3),
        ],
        max_per_location: None,
    },
    UnitSpec {
        unit: Unit::Excavator,
        class: UnitClass::Ship,
        cost: Cost::new(3_500, 1_500, 800),
        structure: 5_000,
        shield: 12.0,
        weapon: 2.0,
        cargo: 0,
        engines: &[],
        rapid_fire: &[],
        requirements: &[
            building(Building::Shipyard, 4),
            tech(Technology::EnergyTechnology, 4),
            tech(Technology::LaserTechnology, 3),
        ],
        max_per_location: None,
    },
    // --- Defences ----------------------------------------------------------
    // Both sources agree except on the ion cannon's price.
    UnitSpec {
        unit: Unit::RocketLauncher,
        class: UnitClass::Defence,
        cost: Cost::new(2_000, 0, 0),
        structure: 2_000,
        shield: 20.0,
        weapon: 80.0,
        cargo: 0,
        engines: &[],
        rapid_fire: &[],
        requirements: &[building(Building::Shipyard, 1)],
        max_per_location: None,
    },
    UnitSpec {
        unit: Unit::LightLaser,
        class: UnitClass::Defence,
        cost: Cost::new(1_500, 500, 0),
        structure: 2_000,
        shield: 25.0,
        weapon: 100.0,
        cargo: 0,
        engines: &[],
        rapid_fire: &[],
        requirements: &[
            building(Building::Shipyard, 2),
            tech(Technology::EnergyTechnology, 1),
            tech(Technology::LaserTechnology, 3),
        ],
        max_per_location: None,
    },
    UnitSpec {
        unit: Unit::HeavyLaser,
        class: UnitClass::Defence,
        cost: Cost::new(6_000, 2_000, 0),
        structure: 8_000,
        shield: 100.0,
        weapon: 250.0,
        cargo: 0,
        engines: &[],
        rapid_fire: &[],
        requirements: &[
            building(Building::Shipyard, 4),
            tech(Technology::EnergyTechnology, 3),
            tech(Technology::LaserTechnology, 6),
        ],
        max_per_location: None,
    },
    UnitSpec {
        unit: Unit::GaussCannon,
        class: UnitClass::Defence,
        cost: Cost::new(20_000, 15_000, 2_000),
        structure: 35_000,
        shield: 200.0,
        weapon: 1_100.0,
        cargo: 0,
        engines: &[],
        rapid_fire: &[],
        requirements: &[
            building(Building::Shipyard, 6),
            tech(Technology::EnergyTechnology, 6),
            tech(Technology::WeaponsTechnology, 3),
            tech(Technology::ShieldingTechnology, 1),
        ],
        max_per_location: None,
    },
    // 5,000/3,000 in the live game, 2,000/6,000 in 2Moons. Build time and score
    // are the same either way, because the sum is.
    UnitSpec {
        unit: Unit::IonCannon,
        class: UnitClass::Defence,
        cost: Cost::new(5_000, 3_000, 0),
        structure: 8_000,
        shield: 500.0,
        weapon: 150.0,
        cargo: 0,
        engines: &[],
        rapid_fire: &[],
        requirements: &[
            building(Building::Shipyard, 4),
            tech(Technology::IonTechnology, 4),
        ],
        max_per_location: None,
    },
    UnitSpec {
        unit: Unit::PlasmaTurret,
        class: UnitClass::Defence,
        cost: Cost::new(50_000, 50_000, 30_000),
        structure: 100_000,
        shield: 300.0,
        weapon: 3_000.0,
        cargo: 0,
        engines: &[],
        rapid_fire: &[],
        requirements: &[
            building(Building::Shipyard, 8),
            tech(Technology::PlasmaTechnology, 7),
        ],
        max_per_location: None,
    },
    UnitSpec {
        unit: Unit::SmallShieldDome,
        class: UnitClass::Defence,
        cost: Cost::new(10_000, 10_000, 0),
        structure: 20_000,
        shield: 2_000.0,
        weapon: 1.0,
        cargo: 0,
        engines: &[],
        rapid_fire: &[],
        requirements: &[
            building(Building::Shipyard, 1),
            tech(Technology::ShieldingTechnology, 2),
        ],
        max_per_location: Some(1),
    },
    UnitSpec {
        unit: Unit::LargeShieldDome,
        class: UnitClass::Defence,
        cost: Cost::new(50_000, 50_000, 0),
        structure: 100_000,
        shield: 10_000.0,
        weapon: 1.0,
        cargo: 0,
        engines: &[],
        rapid_fire: &[],
        requirements: &[
            building(Building::Shipyard, 6),
            tech(Technology::ShieldingTechnology, 6),
        ],
        max_per_location: Some(1),
    },
    // --- Missiles ----------------------------------------------------------
    // From the live game.
    UnitSpec {
        unit: Unit::AntiBallisticMissile,
        class: UnitClass::Missile,
        cost: Cost::new(8_000, 0, 2_000),
        structure: 8_000,
        shield: 1.0,
        weapon: 1.0,
        cargo: 0,
        engines: &[],
        rapid_fire: &[],
        requirements: &[building(Building::MissileSilo, 2)],
        max_per_location: None,
    },
    UnitSpec {
        unit: Unit::InterplanetaryMissile,
        class: UnitClass::Missile,
        cost: Cost::new(12_500, 2_500, 10_000),
        structure: 15_000,
        shield: 1.0,
        weapon: 12_000.0,
        cargo: 0,
        engines: &[],
        rapid_fire: &[],
        requirements: &[
            building(Building::MissileSilo, 4),
            tech(Technology::ImpulseDrive, 1),
        ],
        max_per_location: None,
    },
];
