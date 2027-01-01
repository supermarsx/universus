//! The tables of the guide, made from the rules of the game.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::LazyLock;

use game_alliance::{AllianceRank, AllianceRight};
use game_combat::{
    resolve_battle, Battle, BattleReport, CombatRules, CombatTechnology, Combatant, PlanetStock,
};
use game_economy::{Building, Cost, Drive, Requirement, Technology, Unit, UnitClass};
use game_espionage::{counter_espionage_chance, report_detail_level, ReportDetail};
use game_fleet::{
    plan_mission, Coordinates, DriveLevels, FleetComposition, FleetMissionType, FleetTargetKind,
    MissionRequest, MovementSettings, Resources,
};
use game_moon::mechanics as moon;

use crate::facts;
use crate::markup::Table;
use crate::numbers::Numbers;
use crate::plan::{self, Step};

/// Tables that a text can ask for.
pub const TABLES: &[&str] = &[
    "first_day",
    "mines",
    "energy",
    "storage",
    "positions",
    "buildings",
    "building_costs",
    "technologies",
    "technology_costs",
    "ships",
    "ship_costs",
    "defences",
    "defence_costs",
    "strength",
    "engines",
    "rapid_fire",
    "flights",
    "missions",
    "spy_detail",
    "spy_risk",
    "battle",
    "battle_losses",
    "moon_chance",
    "moon_destruction",
    "phalanx",
    "expeditions",
    "colonies",
    "alliance_rights",
    "worlds",
];

/// The types of planets and moons, the keys of `game_planet_visuals::WorldKind`.
pub const WORLDS: [&str; 18] = [
    "rocky",
    "moon",
    "temperate",
    "jungle",
    "steppe",
    "tundra",
    "ocean",
    "desert",
    "ice",
    "gas_giant",
    "ice_giant",
    "lava",
    "sulfur",
    "clouded",
    "carbon",
    "haze",
    "twilight",
    "city",
];

/// Alliance rights that nothing in the game uses yet, so no page offers them.
const UNUSED_RIGHTS: [AllianceRight; 2] = [
    AllianceRight::ManageResources,
    AllianceRight::ManageTerritory,
];

pub(crate) struct Maker<'a> {
    /// The text of a key, as in `name_of`; `help.` stands for `tables.txt`.
    pub(crate) text: &'a dyn Fn(&str) -> String,
    pub(crate) numbers: Numbers,
}

impl Maker<'_> {
    pub(crate) fn table(&self, name: &str) -> Option<Table> {
        let (head, rows): (Vec<String>, Vec<Vec<String>>) = match name {
            "first_day" => self.first_day(),
            "mines" => self.mines(),
            "energy" => self.energy(),
            "storage" => (
                self.head(&["level", "capacity"]),
                (0..=12)
                    .step_by(2)
                    .map(|level| {
                        vec![
                            self.whole(level),
                            self.whole(game_economy::storage_capacity(level)),
                        ]
                    })
                    .collect(),
            ),
            "positions" => self.positions(),
            "worlds" => (
                self.head(&["type", "look"]),
                WORLDS
                    .map(|kind| {
                        ["world", "world_about"]
                            .map(|part| self.text(&format!("gameplay.{part}.{kind}")))
                            .to_vec()
                    })
                    .to_vec(),
            ),
            "buildings" => self.about("building", Building::ALL.iter().map(|it| it.key())),
            "technologies" => self.about("technology", Technology::ALL.iter().map(|it| it.key())),
            "ships" => self.about("ship", units(&[UnitClass::Ship]).map(Unit::key)),
            "defences" => self.about(
                "defence",
                units(&[UnitClass::Defence, UnitClass::Missile]).map(Unit::key),
            ),
            "building_costs" => self.costs(
                "building",
                Building::ALL.iter().map(|building| {
                    let cost = building.cost(1).expect("level 1 is in the table");
                    (building.key(), cost, building.requirements())
                }),
            ),
            "technology_costs" => self.costs(
                "technology",
                Technology::ALL.iter().map(|technology| {
                    let cost = technology.cost(1).expect("level 1 is in the table");
                    (technology.key(), cost, technology.requirements())
                }),
            ),
            "ship_costs" => self.unit_costs("ship", &[UnitClass::Ship]),
            "defence_costs" => {
                self.unit_costs("defence", &[UnitClass::Defence, UnitClass::Missile])
            }
            "strength" => (
                self.head(&["unit", "hull", "shield", "weapon", "cargo"]),
                units(&[UnitClass::Ship, UnitClass::Defence])
                    .map(|unit| {
                        let spec = unit.spec();
                        vec![
                            self.thing(unit.key()),
                            self.numbers.decimal(spec.hull()),
                            self.numbers.decimal(spec.shield),
                            self.numbers.decimal(spec.weapon),
                            self.whole(spec.cargo),
                        ]
                    })
                    .collect(),
            ),
            "engines" => (
                self.head(&["ship", "engine", "from_level", "speed", "fuel"]),
                units(&[UnitClass::Ship])
                    .flat_map(|unit| unit.spec().engines.iter().map(move |engine| (unit, engine)))
                    .map(|(unit, engine)| {
                        vec![
                            self.thing(unit.key()),
                            self.thing(engine.drive.technology().key()),
                            self.whole(engine.min_level),
                            self.whole(engine.base_speed),
                            self.whole(engine.fuel),
                        ]
                    })
                    .collect(),
            ),
            "rapid_fire" => (
                self.head(&["unit", "shots"]),
                units(&[UnitClass::Ship, UnitClass::Defence])
                    .filter(|unit| !unit.spec().rapid_fire.is_empty())
                    .map(|unit| {
                        let targets: Vec<_> = unit
                            .spec()
                            .rapid_fire
                            .iter()
                            .map(|(target, shots)| {
                                format!("{} {}", self.thing(target.key()), self.whole(*shots))
                            })
                            .collect();
                        vec![self.thing(unit.key()), targets.join(", ")]
                    })
                    .collect(),
            ),
            "flights" => self.flights(),
            "missions" => self.missions(),
            "spy_detail" => self.spy_detail(),
            "spy_risk" => self.spy_risk(),
            "battle" => self.battle(),
            "battle_losses" => self.battle_losses(),
            "moon_chance" => self.moon_chance(),
            "moon_destruction" => self.moon_destruction(),
            "phalanx" => (
                self.head(&["level", "reach"]),
                (1..=10)
                    .map(|level| {
                        let reach =
                            moon::phalanx_reach(level).expect("a phalanx reaches something");
                        vec![self.whole(level), self.whole(reach)]
                    })
                    .collect(),
            ),
            "expeditions" => (
                self.head(&["outcome", "chance"]),
                facts::EXPEDITIONS
                    .iter()
                    .map(|(outcome, chance)| {
                        vec![
                            self.text(&format!("help.outcome.{outcome}")),
                            self.numbers.percent(f64::from(*chance)),
                        ]
                    })
                    .collect(),
            ),
            "colonies" => (
                self.head(&["level", "planets", "expeditions"]),
                (0..=9)
                    .map(|level| {
                        vec![
                            self.whole(level),
                            self.whole(planets(level)),
                            self.whole(expeditions(level)),
                        ]
                    })
                    .collect(),
            ),
            "alliance_rights" => self.alliance_rights(),
            _ => return None,
        };
        let caption = self.text(&format!("help.table.{name}"));
        // Use the canonical keys from the same catalogue order in every
        // language. Names such as Reaper and Crawler differ from the keys.
        let portraits: Vec<_> = match name {
            "buildings" | "building_costs" => Building::ALL.iter().map(|b| b.key()).collect(),
            "technologies" | "technology_costs" => {
                Technology::ALL.iter().map(|t| t.key()).collect()
            }
            "ships" | "ship_costs" => units(&[UnitClass::Ship]).map(Unit::key).collect(),
            "defences" | "defence_costs" => units(&[UnitClass::Defence, UnitClass::Missile])
                .map(Unit::key)
                .collect(),
            "strength" => units(&[UnitClass::Ship, UnitClass::Defence])
                .map(Unit::key)
                .collect(),
            "engines" => units(&[UnitClass::Ship])
                .flat_map(|unit| unit.spec().engines.iter().map(move |_| unit.key()))
                .collect(),
            _ => Vec::new(),
        };
        debug_assert!(portraits.is_empty() || portraits.len() == rows.len());
        Some(Table {
            caption,
            head,
            rows,
            portraits,
        })
    }

    fn text(&self, key: &str) -> String {
        (self.text)(key)
    }

    /// The name of a building, technology, ship or defence.
    fn thing(&self, key: &str) -> String {
        self.text(key)
    }

    fn whole(&self, value: impl Into<i64>) -> String {
        self.numbers.whole(value.into())
    }

    fn head(&self, columns: &[&str]) -> Vec<String> {
        columns
            .iter()
            .map(|column| match *column {
                "metal" | "crystal" | "deuterium" | "energy" => self.thing(column),
                _ => self.text(&format!("help.column.{column}")),
            })
            .collect()
    }

    fn requirements(&self, requirements: &[Requirement]) -> String {
        if requirements.is_empty() {
            return self.text("help.nothing");
        }
        let names: Vec<_> = requirements
            .iter()
            .map(|requirement| {
                let (key, level) = match requirement {
                    Requirement::Building(building, level) => (building.key(), level),
                    Requirement::Technology(technology, level) => (technology.key(), level),
                };
                format!("{} {}", self.thing(key), self.whole(*level))
            })
            .collect();
        names.join(", ")
    }

    fn about<'k>(
        &self,
        first: &str,
        keys: impl Iterator<Item = &'k str>,
    ) -> (Vec<String>, Vec<Vec<String>>) {
        let rows = keys
            .map(|key| vec![self.thing(key), self.text(&format!("about.{key}"))])
            .collect();
        (self.head(&[first, "about"]), rows)
    }

    fn costs(
        &self,
        first: &str,
        lines: impl Iterator<Item = (&'static str, Cost, &'static [Requirement])>,
    ) -> (Vec<String>, Vec<Vec<String>>) {
        let head = self.head(&[first, "metal", "crystal", "deuterium", "energy", "requires"]);
        let rows = lines
            .map(|(key, cost, requirements)| {
                vec![
                    self.thing(key),
                    self.whole(cost.metal),
                    self.whole(cost.crystal),
                    self.whole(cost.deuterium),
                    self.whole(cost.energy),
                    self.requirements(requirements),
                ]
            })
            .collect();
        (head, rows)
    }

    fn unit_costs(&self, first: &str, classes: &[UnitClass]) -> (Vec<String>, Vec<Vec<String>>) {
        let head = self.head(&[first, "metal", "crystal", "deuterium", "requires"]);
        let rows = units(classes)
            .map(|unit| {
                let spec = unit.spec();
                vec![
                    self.thing(unit.key()),
                    self.whole(spec.cost.metal),
                    self.whole(spec.cost.crystal),
                    self.whole(spec.cost.deuterium),
                    self.requirements(spec.requirements),
                ]
            })
            .collect();
        (head, rows)
    }

    fn first_day(&self) -> (Vec<String>, Vec<Vec<String>>) {
        let day = plan::play(plan::FIRST_DAY).expect("the first day can be played");
        let rows = day
            .iter()
            .map(|done| {
                let key = match done.step {
                    Step::Build(building) => building.key(),
                    Step::Research(technology) => technology.key(),
                    Step::Units(unit, _) => unit.key(),
                };
                // Rounded up, or the order would come too early.
                let minutes = |seconds: i64| self.numbers.time((seconds + 59) / 60 * 60);
                vec![
                    self.thing(key),
                    self.whole(done.level),
                    minutes(done.starts),
                    minutes(done.ends),
                ]
            })
            .collect();
        (
            self.head(&["order", "level_or_number", "starts", "ends"]),
            rows,
        )
    }

    fn mines(&self) -> (Vec<String>, Vec<Vec<String>>) {
        let rows = [1, 3, 5, 8, 10, 15, 20, 25, 30]
            .into_iter()
            .map(|level| {
                let values = [
                    game_economy::metal_production(level, 1),
                    game_economy::crystal_production(level, 1),
                    game_economy::deuterium_production(level, plan::TEMPERATURE, 1),
                    game_economy::metal_mine_energy_consumption(level),
                    game_economy::deuterium_synthesizer_energy_consumption(level),
                ];
                std::iter::once(self.whole(level))
                    .chain(values.map(|value| self.whole(value as i64)))
                    .collect()
            })
            .collect();
        let head = self.head(&[
            "level",
            "metal_hour",
            "crystal_hour",
            "deuterium_hour",
            "mine_energy",
            "synthesizer_energy",
        ]);
        (head, rows)
    }

    fn energy(&self) -> (Vec<String>, Vec<Vec<String>>) {
        let rows = [1, 3, 5, 8, 10, 15, 20, 25, 30]
            .into_iter()
            .map(|level| {
                let values = [
                    game_economy::solar_plant_energy(level),
                    game_economy::fusion_reactor_energy(level, 3),
                    game_economy::fusion_reactor_deuterium_consumption(level),
                ];
                std::iter::once(self.whole(level))
                    .chain(values.map(|value| self.whole(value as i64)))
                    .collect()
            })
            .collect();
        (
            self.head(&["level", "solar", "fusion", "fusion_fuel"]),
            rows,
        )
    }

    fn positions(&self) -> (Vec<String>, Vec<Vec<String>>) {
        let rows = facts::POSITIONS
            .iter()
            .zip(1_i64..)
            .map(|((coolest, fewest, most), position)| {
                let hottest = coolest + facts::TEMPERATURE_RANGE;
                let satellite = |temperature| {
                    self.whole(game_economy::solar_satellite_energy(1, temperature) as i64)
                };
                vec![
                    self.whole(position),
                    self.range(self.whole(*coolest), self.whole(hottest)),
                    self.range(self.whole(*fewest), self.whole(*most)),
                    self.range(satellite(*coolest), satellite(hottest)),
                ]
            })
            .collect();
        (
            self.head(&["position", "temperature", "fields", "satellite"]),
            rows,
        )
    }

    fn range(&self, from: String, to: String) -> String {
        self.text("help.range")
            .replace("{from}", &from)
            .replace("{to}", &to)
    }

    fn flights(&self) -> (Vec<String>, Vec<Vec<String>>) {
        let home = Coordinates::new(1, 100, 5);
        let trips = [
            ("position", Coordinates::new(1, 100, 6)),
            ("system", Coordinates::new(1, 101, 5)),
            ("systems_10", Coordinates::new(1, 110, 5)),
            ("systems_100", Coordinates::new(1, 200, 5)),
            ("galaxy", Coordinates::new(2, 100, 5)),
        ];
        let rows = trips
            .iter()
            .map(|(name, target)| {
                let mut row = vec![self.text(&format!("help.trip.{name}"))];
                for speed in [100, 50] {
                    let (seconds, fuel) = trip(&home, target, speed);
                    row.push(self.numbers.time(seconds));
                    row.push(self.whole(fuel));
                }
                row
            })
            .collect();
        (
            self.head(&["trip", "time_full", "fuel_full", "time_half", "fuel_half"]),
            rows,
        )
    }

    fn missions(&self) -> (Vec<String>, Vec<Vec<String>>) {
        use FleetMissionType as Mission;
        let missions = [
            Mission::Transport,
            Mission::Deploy,
            Mission::Attack,
            Mission::Espionage,
            Mission::Harvest,
            Mission::Colonize,
            Mission::Expedition,
            Mission::Destroy,
            Mission::AcsDefend,
        ];
        let targets = [
            (FleetTargetKind::Planet, "planet"),
            (FleetTargetKind::Moon, "moon"),
            (FleetTargetKind::Debris, "debris"),
            (FleetTargetKind::EmptyCoordinate, "empty"),
            (FleetTargetKind::ExpeditionSlot, "expedition"),
        ];
        let rows = missions
            .into_iter()
            .map(|mission| {
                let allowed: Vec<_> = targets
                    .iter()
                    .filter(|(kind, _)| mission.target_kind_allowed(*kind))
                    .map(|(_, name)| self.text(&format!("help.target.{name}")))
                    .collect();
                vec![
                    self.text(&format!("mission.{}", mission.as_str())),
                    allowed.join(", "),
                    self.text(&format!("gameplay.mission_about.{}", mission.as_str())),
                ]
            })
            .collect();
        (self.head(&["mission", "target", "about"]), rows)
    }

    fn spy_detail(&self) -> (Vec<String>, Vec<Vec<String>>) {
        let details = [
            (ReportDetail::Resources, "resources"),
            (ReportDetail::Fleet, "ships"),
            (ReportDetail::Defense, "defences"),
            (ReportDetail::Buildings, "buildings"),
            (ReportDetail::Research, "research"),
        ];
        // The probes that show a thing, for a spy as good as the target and for
        // one who is two levels behind.
        let probes = |mine: u32, theirs: u32, detail: ReportDetail| {
            (1..=10_000).find(|probes| report_detail_level(mine, theirs, *probes) >= detail)
        };
        let rows = details
            .iter()
            .map(|(detail, name)| {
                let score = (0..100)
                    .find(|level| report_detail_level(*level, 0, 1) >= *detail)
                    .expect("a high level shows everything");
                let mut row = vec![self.text(&format!("help.detail.{name}")), self.whole(score)];
                for (mine, theirs) in [(6, 6), (4, 6), (8, 6)] {
                    row.push(self.whole(probes(mine, theirs, *detail).expect("some number does")));
                }
                row
            })
            .collect();
        (
            self.head(&[
                "detail",
                "score",
                "probes_equal",
                "probes_behind",
                "probes_ahead",
            ]),
            rows,
        )
    }

    fn spy_risk(&self) -> (Vec<String>, Vec<Vec<String>>) {
        let rows = [1, 2, 5, 10, 20]
            .into_iter()
            .map(|probes| {
                let mut row = vec![self.whole(probes)];
                for (mine, theirs) in [(6, 6), (4, 6), (8, 6)] {
                    let chance = counter_espionage_chance(mine, theirs, probes) * 100.0;
                    row.push(self.numbers.percent(chance));
                }
                row
            })
            .collect();
        (
            self.head(&["probes", "risk_equal", "risk_behind", "risk_ahead"]),
            rows,
        )
    }

    fn battle(&self) -> (Vec<String>, Vec<Vec<String>>) {
        let count = |forces: &[BTreeMap<Unit, i64>]| {
            self.whole(forces.iter().flat_map(BTreeMap::values).sum::<i64>())
        };
        let rows = example()
            .rounds
            .iter()
            .map(|round| {
                let (attackers, defenders) = (&round.attackers, &round.defenders);
                vec![
                    self.whole(round.number),
                    count(&attackers.forces),
                    self.whole(attackers.shots),
                    self.whole(attackers.lost),
                    count(&defenders.forces),
                    self.whole(defenders.shots),
                    self.whole(defenders.lost),
                ]
            })
            .collect();
        let head = self.head(&[
            "round",
            "attackers",
            "attacker_shots",
            "attacker_lost",
            "defenders",
            "defender_shots",
            "defender_lost",
        ]);
        (head, rows)
    }

    fn battle_losses(&self) -> (Vec<String>, Vec<Vec<String>>) {
        let report = example();
        let sides = [
            ("attacker", &report.attackers),
            ("defender", &report.defenders),
        ];
        let rows = sides
            .iter()
            .flat_map(|(side, combatants)| {
                combatants
                    .iter()
                    .flat_map(|combatant| &combatant.units)
                    .map(move |(unit, outcome)| (side, unit, outcome))
            })
            .map(|(side, unit, outcome)| {
                vec![
                    self.thing(unit.key()),
                    self.text(&format!("help.side.{side}")),
                    self.whole(outcome.start),
                    self.whole(outcome.lost),
                    self.whole(outcome.rebuilt),
                    self.whole(outcome.survived + outcome.rebuilt),
                ]
            })
            .collect();
        (
            self.head(&["unit", "side", "before", "lost", "rebuilt", "after"]),
            rows,
        )
    }

    fn moon_chance(&self) -> (Vec<String>, Vec<Vec<String>>) {
        let rules = moon::MoonRules::default();
        let rows = [1, 5, 10, 15, 20]
            .into_iter()
            .map(|steps| {
                let debris = steps * rules.chance_unit;
                let chance = moon::moon_chance_percent(debris, 0, &rules);
                let (least, most) = moon::diameter_range(chance, &rules);
                vec![
                    self.whole(debris),
                    self.numbers.percent(f64::from(chance)),
                    self.range(self.whole(least), self.whole(most)),
                ]
            })
            .collect();
        (self.head(&["debris", "chance", "diameter"]), rows)
    }

    fn moon_destruction(&self) -> (Vec<String>, Vec<Vec<String>>) {
        let rules = moon::MoonRules::default();
        let rows = [(4_000, 1), (5_000, 5), (7_000, 1), (7_000, 10)]
            .into_iter()
            .map(|(diameter, stations)| {
                vec![
                    self.whole(diameter),
                    self.whole(stations),
                    self.numbers
                        .percent(moon::destroy_chance_percent(stations, diameter, &rules)),
                    self.numbers
                        .percent(moon::deathstar_loss_percent(diameter, &rules)),
                ]
            })
            .collect();
        (
            self.head(&["diameter", "stations", "chance", "station_loss"]),
            rows,
        )
    }

    fn alliance_rights(&self) -> (Vec<String>, Vec<Vec<String>>) {
        let ranks = AllianceRank::ALL;
        let rights: Vec<BTreeSet<_>> = ranks.iter().map(|rank| rank.default_rights()).collect();
        let head = std::iter::once(self.text("help.column.right"))
            .chain(
                ranks
                    .iter()
                    .map(|rank| self.text(&format!("social.rank_name.{}", rank.key()))),
            )
            .collect();
        let rows = AllianceRight::ALL
            .into_iter()
            .filter(|right| !UNUSED_RIGHTS.contains(right))
            .map(|right| {
                std::iter::once(self.text(&format!("social.right.{}", right.key())))
                    .chain(ranks.iter().zip(&rights).map(|(rank, rights)| {
                        let held = rank.has_every_right() || rights.contains(&right);
                        self.text(if held { "help.yes" } else { "help.no" })
                    }))
                    .collect()
            })
            .collect();
        (head, rows)
    }
}

fn units(classes: &[UnitClass]) -> impl Iterator<Item = Unit> + '_ {
    classes.iter().flat_map(|class| Unit::of_class(*class))
}

/// `planet_limit` of `platform-db`, which a test there compares.
pub fn planets(astrophysics: i32) -> i32 {
    1 + (astrophysics + 1) / 2
}

/// Expeditions at the same time.
pub fn expeditions(astrophysics: i32) -> i32 {
    f64::from(astrophysics).sqrt() as i32
}

/// Small cargo ships in the flights of the guide, and their owner's research.
pub(crate) const TRIP_SHIPS: i64 = 10;
pub(crate) const TRIP_LEVEL: i32 = 6;

/// Seconds and fuel one way.
fn trip(home: &Coordinates, target: &Coordinates, speed_percent: i32) -> (i64, i64) {
    let mut composition = FleetComposition::new();
    composition.add(Unit::SmallCargo.key(), TRIP_SHIPS);
    let mut settings = MovementSettings::default();
    settings.planning.speed_percent = speed_percent;
    debug_assert_eq!(Unit::SmallCargo.spec().engines[0].drive, Drive::Combustion);
    let plan = plan_mission(
        MissionRequest {
            mission_type: FleetMissionType::Transport,
            target_kind: FleetTargetKind::Planet,
            origin: home,
            target,
            composition: &composition,
            cargo: &Resources::zero(),
        },
        DriveLevels {
            combustion: TRIP_LEVEL,
            ..DriveLevels::default()
        },
        settings,
    )
    .expect("the flights of the guide are allowed");
    (plan.base.travel_time_seconds, plan.base.fuel_required)
}

/// Units of the battle in the guide.
pub(crate) const ATTACKERS: &[(Unit, i64)] = &[(Unit::Cruiser, 12), (Unit::LargeCargo, 4)];
pub(crate) const DEFENDERS: &[(Unit, i64)] = &[
    (Unit::LightFighter, 60),
    (Unit::RocketLauncher, 20),
    (Unit::LightLaser, 10),
];
pub(crate) const STOCK: PlanetStock = PlanetStock {
    metal: 90_000,
    crystal: 40_000,
    deuterium: 12_000,
};

/// A battle by the usual rules, always the same one.
pub(crate) fn example() -> &'static BattleReport {
    static REPORT: LazyLock<BattleReport> = LazyLock::new(|| {
        let side = |units: &[(Unit, i64)]| Combatant {
            technology: CombatTechnology {
                weapons: 3,
                shielding: 3,
                armour: 3,
            },
            units: units.iter().copied().collect(),
            ..Combatant::default()
        };
        let battle = Battle {
            attackers: vec![side(ATTACKERS)],
            defenders: vec![side(DEFENDERS)],
            stock: STOCK,
        };
        resolve_battle(&battle, &CombatRules::default(), &[7; 32]).expect("the example is valid")
    });
    &REPORT
}
