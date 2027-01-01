//! The table is checked against figures written down separately here, taken from
//! the published data sheets and the three original Universus designs.

use game_economy::{
    missing_requirements, unit_spec, Building, Cost, Drive, Location, Requirement, RulesError,
    Technology, Unit, UnitClass,
};

/// name, metal, crystal, deuterium, structure, shield, weapon, cargo, speed, fuel
type Row = (&'static str, i64, i64, i64, i64, f64, f64, i64, i64, i64);

#[rustfmt::skip]
const DATA_SHEET: &[Row] = &[
    ("small_cargo",             2_000,     2_000,         0,     4_000,     10.0,       5.0,     5_000,       5_000,    10),
    ("large_cargo",             6_000,     6_000,         0,    12_000,     25.0,       5.0,    25_000,       7_500,    50),
    ("light_fighter",           3_000,     1_000,         0,     4_000,     10.0,      50.0,        50,      12_500,    20),
    ("heavy_fighter",           6_000,     4_000,         0,    10_000,     25.0,     150.0,       100,      10_000,    75),
    ("cruiser",                20_000,     7_000,     2_000,    27_000,     50.0,     400.0,       800,      15_000,   300),
    ("battleship",             45_000,    15_000,         0,    60_000,    200.0,   1_000.0,     1_500,      10_000,   500),
    ("battlecruiser",          30_000,    40_000,    15_000,    70_000,    400.0,     700.0,       750,      10_000,   250),
    ("bomber",                 50_000,    25_000,    15_000,    75_000,    500.0,   1_000.0,       500,       4_000,   700),
    ("destroyer",              60_000,    50_000,    15_000,   110_000,    500.0,   2_000.0,     2_000,       5_000, 1_000),
    ("deathstar",           5_000_000, 4_000_000, 1_000_000, 9_000_000, 50_000.0, 200_000.0, 1_000_000,         100,     1),
    ("recycler",               10_000,     6_000,     2_000,    16_000,     10.0,       1.0,    20_000,       2_000,   300),
    ("espionage_probe",             0,     1_000,         0,     1_000,     0.01,      0.01,         0, 100_000_000,     1),
    ("colony_ship",            10_000,    20_000,    10_000,    30_000,    100.0,      50.0,     7_500,       2_500, 1_000),
    ("solar_satellite",             0,     2_000,       500,     2_000,      1.0,       1.0,         0,           0,     0),
    ("salvager",               65_000,    35_000,    18_000,   100_000,    380.0,   1_450.0,    12_000,       6_500,   780),
    ("surveyor",                8_000,    13_000,     4_000,    21_000,     90.0,     160.0,     6_500,      18_000,   130),
    ("excavator",               3_500,     1_500,       800,     5_000,     12.0,       2.0,         0,           0,     0),
    ("rocket_launcher",         2_000,         0,         0,     2_000,     20.0,      80.0,         0,           0,     0),
    ("light_laser",             1_500,       500,         0,     2_000,     25.0,     100.0,         0,           0,     0),
    ("heavy_laser",             6_000,     2_000,         0,     8_000,    100.0,     250.0,         0,           0,     0),
    ("gauss_cannon",           20_000,    15_000,     2_000,    35_000,    200.0,   1_100.0,         0,           0,     0),
    ("ion_cannon",              5_000,     3_000,         0,     8_000,    500.0,     150.0,         0,           0,     0),
    ("plasma_turret",          50_000,    50_000,    30_000,   100_000,    300.0,   3_000.0,         0,           0,     0),
    ("small_shield_dome",      10_000,    10_000,         0,    20_000,  2_000.0,       1.0,         0,           0,     0),
    ("large_shield_dome",      50_000,    50_000,         0,   100_000, 10_000.0,       1.0,         0,           0,     0),
    ("anti_ballistic_missile",  8_000,         0,     2_000,     8_000,      1.0,       1.0,         0,           0,     0),
    ("interplanetary_missile", 12_500,     2_500,    10_000,    15_000,      1.0,  12_000.0,         0,           0,     0),
];

#[test]
fn every_unit_matches_the_published_data_sheet() {
    assert_eq!(DATA_SHEET.len(), Unit::ALL.len());
    for &(name, metal, crystal, deuterium, structure, shield, weapon, cargo, speed, fuel) in
        DATA_SHEET
    {
        let spec = unit_spec(name).unwrap();
        assert_eq!(spec.cost, Cost::new(metal, crystal, deuterium), "{name}");
        assert_eq!(spec.structure, structure, "{name}");
        assert_eq!(spec.shield, shield, "{name}");
        assert_eq!(spec.weapon, weapon, "{name}");
        assert_eq!(spec.cargo, cargo, "{name}");
        let first = spec.engines.first();
        assert_eq!(first.map_or(0, |engine| engine.base_speed), speed, "{name}");
        assert_eq!(first.map_or(0, |engine| engine.fuel), fuel, "{name}");
    }
}

#[test]
fn table_is_in_enum_order() {
    for unit in Unit::ALL {
        assert_eq!(unit.spec().unit, *unit);
        assert_eq!(Unit::parse(unit.key()), Ok(*unit));
    }
}

/// In OGame, structural integrity equals metal plus crystal for every unit.
#[test]
fn structure_equals_metal_plus_crystal() {
    for unit in Unit::ALL {
        let spec = unit.spec();
        assert_eq!(
            spec.structure,
            spec.cost.metal + spec.cost.crystal,
            "{unit}"
        );
    }
    assert_eq!(Unit::Deathstar.spec().hull(), 900_000.0);
    assert_eq!(Unit::LightFighter.spec().hull(), 400.0);
}

#[test]
fn rapid_fire_matches_the_published_table() {
    let expected: &[(&str, &[(&str, u32)])] = &[
        ("heavy_fighter", &[("small_cargo", 3)]),
        ("cruiser", &[("light_fighter", 6), ("rocket_launcher", 10)]),
        (
            "battlecruiser",
            &[
                ("small_cargo", 3),
                ("large_cargo", 3),
                ("heavy_fighter", 4),
                ("cruiser", 4),
                ("battleship", 7),
            ],
        ),
        (
            "bomber",
            &[
                ("rocket_launcher", 20),
                ("light_laser", 20),
                ("heavy_laser", 10),
                ("ion_cannon", 10),
            ],
        ),
        ("destroyer", &[("light_laser", 10), ("battlecruiser", 2)]),
        (
            "deathstar",
            &[
                ("small_cargo", 250),
                ("large_cargo", 250),
                ("colony_ship", 250),
                ("recycler", 250),
                ("salvager", 8),
                ("surveyor", 60),
                ("excavator", 300),
                ("light_fighter", 200),
                ("heavy_fighter", 100),
                ("cruiser", 33),
                ("battleship", 30),
                ("bomber", 25),
                ("battlecruiser", 15),
                ("destroyer", 5),
                ("rocket_launcher", 200),
                ("light_laser", 200),
                ("heavy_laser", 100),
                ("ion_cannon", 100),
                ("gauss_cannon", 50),
            ],
        ),
    ];
    for attacker in Unit::ALL {
        let spec = attacker.spec();
        let special = expected
            .iter()
            .find(|(name, _)| *name == attacker.key())
            .map_or(&[][..], |(_, targets)| *targets);
        for target in Unit::ALL {
            let is_soft = matches!(target, Unit::EspionageProbe | Unit::SolarSatellite);
            let want = if is_soft && spec.is_mobile() && *attacker != Unit::EspionageProbe {
                if *attacker == Unit::Deathstar {
                    1_250
                } else {
                    5
                }
            } else {
                special
                    .iter()
                    .find(|(name, _)| *name == target.key())
                    .map_or(1, |(_, shots)| *shots)
            };
            assert_eq!(
                spec.rapid_fire_against(*target),
                want,
                "{attacker} against {target}"
            );
        }
    }
}

#[test]
fn unknown_names_are_errors() {
    for name in [
        "",
        "fighter",
        "defender",
        "turret",
        "pathfinder",
        "deathstars",
    ] {
        assert_eq!(
            unit_spec(name).unwrap_err(),
            RulesError::UnknownUnit(name.to_string())
        );
    }
    assert!(Building::parse("castle").is_err());
    assert!(Technology::parse("alchemy").is_err());
    assert!(Technology::parse("tech").is_err());
}

#[test]
fn common_spellings_are_accepted() {
    for name in ["small_cargo", "smallCargo", "SmallCargo", "Small Cargo"] {
        assert_eq!(Unit::parse(name), Ok(Unit::SmallCargo));
    }
    assert_eq!(Unit::parse("ABM"), Ok(Unit::AntiBallisticMissile));
    assert_eq!(Building::parse("metalMine"), Ok(Building::MetalMine));
    for name in ["armor_technology", "ArmourTechnology", "armour_tech"] {
        assert_eq!(Technology::parse(name), Ok(Technology::ArmourTechnology));
    }
    for technology in Technology::ALL {
        assert_eq!(Technology::parse(technology.key()), Ok(*technology));
        assert_eq!(Technology::parse(technology.column()), Ok(*technology));
    }
}

#[test]
fn canonical_and_flexible_catalogue_names_agree() {
    // The fallback historically strips everything except ASCII letters and
    // digits, including separators outside the ASCII range.
    fn alternate(key: &str) -> String {
        format!(" {}! ", key.to_uppercase().replace('_', "–"))
    }
    for &building in Building::ALL {
        assert_eq!(Building::parse(building.key()), Ok(building));
        assert_eq!(Building::parse(&alternate(building.key())), Ok(building));
    }
    for &technology in Technology::ALL {
        assert_eq!(
            Technology::parse(&alternate(technology.key())),
            Ok(technology)
        );
        let short = technology.key().replace("_technology", "_tech");
        assert_eq!(Technology::parse(&short), Ok(technology));
    }
    for &unit in Unit::ALL {
        assert_eq!(Unit::parse(&alternate(unit.key())), Ok(unit));
    }
    assert_eq!(
        Technology::parse("IGRN"),
        Ok(Technology::IntergalacticResearchNetwork)
    );
    assert_eq!(Unit::parse("IPM"), Ok(Unit::InterplanetaryMissile));
    assert_eq!(Unit::parse("Large Cargo Vessel"), Ok(Unit::LargeCargo));
    assert_eq!(Unit::parse("Small Cargo Vessel"), Ok(Unit::SmallCargo));
    assert_eq!(
        Unit::parse("Anti-Ballistic Missiles"),
        Ok(Unit::AntiBallisticMissile)
    );
    assert_eq!(
        Unit::parse("Interplanetary Missiles"),
        Ok(Unit::InterplanetaryMissile)
    );
    assert_eq!(
        Technology::parse("armor_techs"),
        Err(RulesError::UnknownTechnology("armor_techs".into()))
    );
}

#[test]
fn classes_decide_debris_combat_and_limits() {
    assert_eq!(Unit::of_class(UnitClass::Ship).count(), 17);
    assert_eq!(Unit::of_class(UnitClass::Defence).count(), 8);
    assert_eq!(Unit::of_class(UnitClass::Missile).count(), 2);
    let satellite = Unit::SolarSatellite.spec();
    assert!(satellite.fights() && satellite.leaves_debris() && !satellite.is_mobile());
    assert!(!Unit::RocketLauncher.spec().leaves_debris());
    assert!(!Unit::InterplanetaryMissile.spec().fights());
    for unit in Unit::ALL {
        let dome = matches!(unit, Unit::SmallShieldDome | Unit::LargeShieldDome);
        assert_eq!(unit.spec().max_per_location, dome.then_some(1), "{unit}");
    }
}

#[test]
fn engine_upgrades_match_the_published_levels() {
    let engines = |unit: Unit| {
        unit.spec()
            .engines
            .iter()
            .map(|engine| {
                (
                    engine.drive,
                    engine.min_level,
                    engine.base_speed,
                    engine.fuel,
                )
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(
        engines(Unit::SmallCargo),
        [
            (Drive::Combustion, 0, 5_000, 10),
            (Drive::Impulse, 5, 10_000, 20)
        ]
    );
    assert_eq!(
        engines(Unit::Bomber),
        [
            (Drive::Impulse, 0, 4_000, 700),
            (Drive::Hyperspace, 8, 5_000, 700)
        ]
    );
    assert_eq!(
        engines(Unit::Recycler),
        [
            (Drive::Combustion, 0, 2_000, 300),
            (Drive::Impulse, 17, 4_000, 600),
            (Drive::Hyperspace, 15, 6_000, 900)
        ]
    );
}

#[test]
fn level_costs_match_hand_calculation() {
    // 48 * 1.6^2 = 122.88 and 24 * 1.6^2 = 61.44
    assert_eq!(Building::CrystalMine.cost(3), Ok(Cost::new(122, 61, 0)));
    // 900, 360 and 180 times 1.8
    assert_eq!(
        Building::FusionReactor.cost(2),
        Ok(Cost::new(1_620, 648, 324))
    );
    // Moon spec 4.1: 20k/40k/0, doubling.
    assert_eq!(
        Building::LunarBase.cost(1),
        Ok(Cost::new(20_000, 40_000, 0))
    );
    assert_eq!(
        Building::LunarBase.cost(3),
        Ok(Cost::new(80_000, 160_000, 0))
    );
    // 200 * 5^2, 50 * 5^2, and energy 50 * 2.5^2 = 312.5
    let dock = Building::SpaceDock.cost(3).unwrap();
    assert_eq!(
        (dock.metal, dock.deuterium, dock.energy),
        (5_000, 1_250, 312)
    );
    // 300,000 * 3
    let graviton = Technology::GravitonTechnology.cost(2).unwrap();
    assert_eq!((graviton.metal, graviton.energy), (0, 900_000));
    // 4,000 * 1.75^2
    assert_eq!(
        Technology::Astrophysics.cost(3),
        Ok(Cost::new(12_250, 24_500, 12_250))
    );
}

#[test]
fn impossible_levels_and_amounts_are_errors() {
    assert_eq!(
        Building::MetalMine.cost(0),
        Err(RulesError::InvalidLevel(0))
    );
    assert_eq!(Building::JumpGate.cost(60), Err(RulesError::Overflow));
    assert_eq!(
        Technology::EnergyTechnology.cost(i32::MAX),
        Err(RulesError::Overflow)
    );
    assert_eq!(
        Unit::Deathstar.spec().cost.times(i64::MAX),
        Err(RulesError::Overflow)
    );
    assert!(Unit::Cruiser.spec().cost.times(-1).is_err());
    assert_eq!(
        Unit::Cruiser.spec().cost.times(3),
        Ok(Cost::new(60_000, 21_000, 6_000))
    );
}

#[test]
fn the_older_cost_functions_agree_apart_from_the_documented_differences() {
    for building in Building::ALL {
        for level in 1..=20 {
            let new = building.cost(level).unwrap();
            let old = game_economy::building_cost(&building.key().replace('_', ""), level);
            assert_eq!(new.metal as f64, old.metal, "{building} {level}");
            assert_eq!(new.crystal as f64, old.crystal, "{building} {level}");
            assert_eq!(new.deuterium as f64, old.deuterium, "{building} {level}");
            if *building != Building::SpaceDock {
                assert_eq!(new.energy as f64, old.energy, "{building} {level}");
            }
        }
    }
    for technology in Technology::ALL {
        let new = technology.cost(7).unwrap();
        let old = game_economy::research_cost(&technology.key().replace('_', ""), 7);
        assert_eq!(new.metal as f64, old.metal, "{technology}");
        assert_eq!(new.crystal as f64, old.crystal, "{technology}");
        assert_eq!(new.deuterium as f64, old.deuterium, "{technology}");
    }
    // The string-based functions still separate ships from defences.
    assert_eq!(game_economy::ship_cost("RocketLauncher").metal, 0.0);
    assert_eq!(game_economy::defense_cost("Cruiser").metal, 0.0);
    assert_eq!(game_economy::defense_cost("IonCannon").metal, 5_000.0);
}

#[test]
fn requirements_follow_the_specification_and_the_classic_tree() {
    use Requirement::{Building as B, Technology as T};
    let has = |list: &[Requirement], wanted: &[Requirement]| {
        assert_eq!(list.len(), wanted.len(), "{list:?}");
        for requirement in wanted {
            assert!(list.contains(requirement), "{requirement} not in {list:?}");
        }
    };
    // Moon spec sections 4.2, 4.3 and 11.
    has(
        Building::SensorPhalanx.requirements(),
        &[
            B(Building::LunarBase, 1),
            T(Technology::ComputerTechnology, 8),
        ],
    );
    has(
        Building::JumpGate.requirements(),
        &[
            B(Building::LunarBase, 1),
            B(Building::Shipyard, 1),
            T(Technology::HyperspaceTechnology, 7),
        ],
    );
    has(
        Unit::Deathstar.spec().requirements,
        &[
            B(Building::Shipyard, 12),
            T(Technology::HyperspaceTechnology, 6),
            T(Technology::HyperspaceDrive, 6),
            T(Technology::GravitonTechnology, 1),
        ],
    );
    has(
        Unit::GaussCannon.spec().requirements,
        &[
            B(Building::Shipyard, 6),
            T(Technology::EnergyTechnology, 6),
            T(Technology::WeaponsTechnology, 3),
            T(Technology::ShieldingTechnology, 1),
        ],
    );
    has(
        Unit::PlasmaTurret.spec().requirements,
        &[B(Building::Shipyard, 8), T(Technology::PlasmaTechnology, 7)],
    );
}

#[test]
fn missing_requirements_lists_only_what_is_unmet() {
    let missing = missing_requirements(
        Unit::Cruiser.spec().requirements,
        |_| 5,
        |technology| i32::from(technology == Technology::ImpulseDrive) * 4,
    );
    assert_eq!(
        missing,
        [Requirement::Technology(Technology::IonTechnology, 2)]
    );
}

/// Walks the tree from an empty planet. Anything that never becomes available
/// would be impossible to build in the game.
#[test]
fn everything_can_be_reached_from_an_empty_planet() {
    let mut buildings: Vec<Building> = Vec::new();
    let mut technologies: Vec<Technology> = Vec::new();
    let open = |requirements: &[Requirement], b: &[Building], t: &[Technology]| {
        requirements.iter().all(|requirement| match requirement {
            Requirement::Building(building, _) => b.contains(building),
            Requirement::Technology(technology, _) => t.contains(technology),
        })
    };
    loop {
        let before = buildings.len() + technologies.len();
        for building in Building::ALL {
            if !buildings.contains(building)
                && open(building.requirements(), &buildings, &technologies)
            {
                buildings.push(*building);
            }
        }
        for technology in Technology::ALL {
            if !technologies.contains(technology)
                && open(technology.requirements(), &buildings, &technologies)
            {
                technologies.push(*technology);
            }
        }
        if buildings.len() + technologies.len() == before {
            break;
        }
    }
    assert_eq!(buildings.len(), Building::ALL.len());
    assert_eq!(technologies.len(), Technology::ALL.len());
    for unit in Unit::ALL {
        assert!(
            open(unit.spec().requirements, &buildings, &technologies),
            "{unit}"
        );
    }
}

#[test]
fn buildings_know_where_they_may_stand() {
    assert!(!Building::MissileSilo.allowed_on(Location::Moon));
    assert!(!Building::MetalMine.allowed_on(Location::Moon));
    assert!(!Building::LunarBase.allowed_on(Location::Planet));
    assert_eq!(
        Building::Shipyard.column(Location::Moon),
        Some("moon_shipyard")
    );
    let on_moon = Building::ALL
        .iter()
        .filter(|building| building.allowed_on(Location::Moon))
        .count();
    assert_eq!(on_moon, 6);
}

#[test]
fn excavator_support_is_limited_by_inventory_mines_and_peak_output() {
    use game_economy::{active_excavators, EXCAVATOR_BONUS_PERCENT, EXCAVATOR_ENERGY};
    assert_eq!(active_excavators(5, 0, 0, 0), 0);
    assert_eq!(active_excavators(99, 2, 3, 4), 9);
    assert_eq!(active_excavators(4, 2, 3, 4), 4);
    let active = active_excavators(i64::MAX, i32::MAX, i32::MAX, i32::MAX);
    assert_eq!(active * EXCAVATOR_BONUS_PERCENT, 25);
    assert_eq!(active * EXCAVATOR_ENERGY, 250);
}
