//! Expected figures were calculated by hand or with a decimal calculator from
//! the published formulas; the working is next to each one.

use game_economy::{Drive, Unit};
use game_fleet::{
    flight_distance, plan_mission, ship_movement, Coordinates, DriveLevels, FleetComposition,
    FleetMissionType, FleetPlanningConfig, FleetTargetKind, MissionPlan, MissionPlanningError,
    MissionRequest, MovementSettings, Resources,
};

fn fleet(ships: &[(&str, i64)]) -> FleetComposition {
    let mut composition = FleetComposition::new();
    for (name, count) in ships {
        composition.add(name, *count);
    }
    composition
}

struct Flight {
    mission: FleetMissionType,
    kind: FleetTargetKind,
    from: (i32, i32, i32),
    to: (i32, i32, i32),
    ships: FleetComposition,
    cargo: Resources,
    drives: DriveLevels,
    settings: MovementSettings,
}

impl Flight {
    fn transport(ships: &[(&str, i64)]) -> Self {
        Self {
            mission: FleetMissionType::Transport,
            kind: FleetTargetKind::Planet,
            from: (1, 1, 1),
            to: (1, 1, 2),
            ships: fleet(ships),
            cargo: Resources::zero(),
            drives: DriveLevels::default(),
            settings: MovementSettings::default(),
        }
    }

    fn drives(mut self, combustion: i32, impulse: i32, hyperspace: i32) -> Self {
        self.drives = DriveLevels {
            combustion,
            impulse,
            hyperspace,
        };
        self
    }

    fn plan(&self) -> Result<MissionPlan, MissionPlanningError> {
        plan_mission(
            MissionRequest {
                mission_type: self.mission,
                target_kind: self.kind,
                origin: &Coordinates::new(self.from.0, self.from.1, self.from.2),
                target: &Coordinates::new(self.to.0, self.to.1, self.to.2),
                composition: &self.ships,
                cargo: &self.cargo,
            },
            self.drives,
            self.settings,
        )
    }

    fn seconds(&self) -> i64 {
        self.plan().unwrap().base.travel_time_seconds
    }
}

#[test]
fn small_cargo_to_the_next_slot_takes_4972_seconds() {
    // 10 + 3500 * sqrt(10 * 1005 / 5000) = 4972.106
    let plan = Flight::transport(&[("small_cargo", 1)]).plan().unwrap();
    assert_eq!(plan.base.distance, 1_005);
    assert_eq!(plan.base.fleet_speed, 5_000);
    assert_eq!(plan.base.travel_time_seconds, 4_972);
}

#[test]
fn battleship_to_the_next_galaxy_takes_15662_seconds() {
    // 10 + 3500 * sqrt(10 * 20000 / 10000) = 15662.476
    let mut flight = Flight::transport(&[("battleship", 1)]);
    flight.to = (2, 1, 1);
    assert_eq!(flight.seconds(), 15_662);
}

#[test]
fn higher_drives_shorten_the_flight() {
    let small_cargo = || Flight::transport(&[("small_cargo", 1)]);
    // Combustion 6: speed 5000 * 1.6 = 8000, 3932.890 s
    assert_eq!(small_cargo().drives(6, 0, 0).seconds(), 3_933);
    // Impulse 5 swaps the engine: speed 10000 * 2 = 20000, 2491.053 s
    assert_eq!(small_cargo().drives(6, 5, 0).seconds(), 2_491);
    // Impulse 4 does not.
    assert_eq!(small_cargo().drives(6, 4, 0).seconds(), 3_933);
    // A drive the ship does not use changes nothing.
    assert_eq!(small_cargo().drives(0, 0, 20).seconds(), 4_972);
}

#[test]
fn engines_use_the_classic_bonus_per_level() {
    let at = |unit, combustion, impulse, hyperspace| {
        let movement = ship_movement(
            unit,
            DriveLevels {
                combustion,
                impulse,
                hyperspace,
            },
            1_000,
        )
        .unwrap();
        (movement.drive, movement.speed, movement.fuel)
    };
    // 12500 * 1.10, 15000 * 1.20 and 10000 * 1.30
    assert_eq!(
        at(Unit::LightFighter, 1, 0, 0),
        (Drive::Combustion, 13_750, 20)
    );
    assert_eq!(at(Unit::Cruiser, 0, 1, 0), (Drive::Impulse, 18_000, 300));
    assert_eq!(
        at(Unit::Battleship, 0, 0, 1),
        (Drive::Hyperspace, 13_000, 500)
    );
    // Bomber: 4000 * 2.2 on impulse 6, then 5000 * 3.4 at hyperspace 8.
    assert_eq!(at(Unit::Bomber, 0, 6, 7), (Drive::Impulse, 8_800, 700));
    assert_eq!(at(Unit::Bomber, 0, 6, 8), (Drive::Hyperspace, 17_000, 700));
    // Recycler: 4000 * 4.4 at impulse 17, 6000 * 5.5 at hyperspace 15.
    assert_eq!(
        at(Unit::Recycler, 10, 17, 14),
        (Drive::Impulse, 17_600, 600)
    );
    assert_eq!(
        at(Unit::Recycler, 10, 17, 15),
        (Drive::Hyperspace, 33_000, 900)
    );
    // Double ship speed.
    assert_eq!(
        ship_movement(Unit::Deathstar, DriveLevels::default(), 2_000)
            .unwrap()
            .speed,
        200
    );
}

#[test]
fn research_never_makes_a_ship_slower() {
    for unit in Unit::ALL.iter().filter(|unit| unit.spec().is_mobile()) {
        let speed = |c: i32, i: i32, h: i32| {
            let drives = DriveLevels {
                combustion: c,
                impulse: i,
                hyperspace: h,
            };
            ship_movement(*unit, drives, 1_000).unwrap().speed
        };
        for level in 0..30 {
            for other in [0, 10, 25] {
                assert!(speed(level + 1, other, other) >= speed(level, other, other));
                assert!(speed(other, level + 1, other) >= speed(other, level, other));
                assert!(speed(other, other, level + 1) >= speed(other, other, level));
            }
        }
    }
}

#[test]
fn speed_settings_change_the_duration() {
    let mut flight = Flight::transport(&[("small_cargo", 1)]);
    // Half throttle: 10 + 7000 * 1.41774 = 9934.213
    flight.settings.planning.speed_percent = 50;
    assert_eq!(flight.seconds(), 9_934);
    // Universe speed 4 and fleet speed 2.5 divide by 10: 497.211
    flight.settings.planning.speed_percent = 100;
    flight.settings.planning.universe_speed = 4;
    flight.settings.fleet_speed_multiplier_milli = 2_500;
    assert_eq!(flight.seconds(), 497);
    // Four times the ship speed halves the root: 2491.053
    flight.settings = MovementSettings {
        ship_speed_multiplier_milli: 4_000,
        ..MovementSettings::default()
    };
    assert_eq!(flight.seconds(), 2_491);
}

#[test]
fn fuel_follows_the_classic_formula() {
    let fuel = |flight: &Flight| flight.plan().unwrap().base.movement_fuel_required;
    // 1 + round(100 * 1005 / 35000 * 4 = 11.486)
    let mut ten = Flight::transport(&[("small_cargo", 10)]);
    assert_eq!(fuel(&ten), 12);
    // 1 + round(100 * 1005 / 35000 * 2.25 = 6.461)
    ten.settings.planning.speed_percent = 50;
    assert_eq!(fuel(&ten), 7);
    // The impulse engine burns 20 instead of 10: 1 + round(22.971)
    let ten = Flight::transport(&[("small_cargo", 10)]).drives(0, 5, 0);
    assert_eq!(fuel(&ten), 24);
    // Large cargo sets the pace at 7500; the light fighter throttles back.
    // 50*2795/35000*4 = 15.971; 20*2795/35000*(1+sqrt(0.6))^2 = 5.030; sum 21.001
    let mut mixed = Flight::transport(&[("large_cargo", 1), ("light_fighter", 1)]);
    mixed.to = (1, 2, 1);
    assert_eq!(fuel(&mixed), 22);
    // Without throttling back it would be 1 + round(22.36) = 23.
    // Double fuel: 1 + round(42.002)
    mixed.settings.planning.fuel_multiplier_milli = 2_000;
    assert_eq!(fuel(&mixed), 43);
}

#[test]
fn all_mobile_ships_contribute_once_in_catalogue_order() {
    let mut flight = Flight::transport(&[]).drives(13, 11, 9);
    flight.to = (2, 134, 7);
    flight.settings.planning.speed_percent = 70;
    let ships: Vec<_> = Unit::ALL
        .iter()
        .copied()
        .filter(|unit| unit.spec().is_mobile())
        .map(|unit| (unit.key(), 100 + unit as i64))
        .collect();
    flight.ships = fleet(&ships);
    let expected = flight.plan().unwrap();
    let capacity: i64 = ships
        .iter()
        .map(|(key, count)| Unit::parse(key).unwrap().spec().cargo * count)
        .sum();
    assert_eq!(expected.base.cargo_capacity, capacity);
    assert_eq!(expected.base.distance, 20_000);
    // Alternate spellings and insertion order must not affect fuel rounding.
    flight.ships = FleetComposition::new();
    for (key, count) in ships.iter().rev() {
        flight
            .ships
            .add(&key.replace('_', " ").to_uppercase(), *count);
    }
    assert_eq!(flight.plan().unwrap(), expected);
}

#[test]
fn a_moon_is_five_from_its_planet() {
    let here = Coordinates::new(1, 2, 3);
    assert_eq!(flight_distance(&here, &here), 5);
    assert_eq!(flight_distance(&here, &Coordinates::new(1, 2, 4)), 1_005);
    assert_eq!(flight_distance(&here, &Coordinates::new(1, 3, 3)), 2_795);
    assert_eq!(flight_distance(&here, &Coordinates::new(3, 3, 3)), 40_000);
}

#[test]
fn moon_destruction_takes_at_least_thirty_minutes() {
    let mut flight = Flight::transport(&[("deathstar", 1)]);
    flight.mission = FleetMissionType::Destroy;
    flight.kind = FleetTargetKind::Moon;
    flight.to = flight.from;
    // 10 + 3500 * sqrt(50 / 100) = 2484.874 s, already long enough
    assert_eq!(flight.seconds(), 2_485);
    // At universe speed 10 it would be 248 s.
    flight.settings.planning.universe_speed = 10;
    assert_eq!(flight.seconds(), 1_800);
    flight.settings.min_destroy_flight_seconds = 3_600;
    assert_eq!(flight.seconds(), 3_600);
    // Other missions are not held back.
    flight.mission = FleetMissionType::Attack;
    assert_eq!(flight.seconds(), 248);
}

#[test]
fn waiting_costs_a_tenth_of_consumption_per_hour() {
    let mut flight = Flight::transport(&[("small_cargo", 10)]);
    flight.mission = FleetMissionType::AcsDefend;
    flight.settings.planning.hold_seconds = 7_200;
    // 10 ships * 10 / 10 * 2 h
    assert_eq!(flight.plan().unwrap().base.holding_fuel_required, 20);
    flight.mission = FleetMissionType::Transport;
    assert!(flight.plan().is_err());

    flight.mission = FleetMissionType::Expedition;
    flight.kind = FleetTargetKind::ExpeditionSlot;
    flight.to = (1, 1, 16);
    let plan = flight.plan().unwrap();
    assert_eq!(plan.base.holding_fuel_required, 20);
    assert_eq!(plan.base.applied_hold_seconds, 7_200);
    flight.settings.planning.hold_seconds = 48 * 3_600 + 1;
    assert!(flight.plan().is_err());
}

#[test]
fn cargo_must_fit_beside_the_fuel() {
    let mut flight = Flight::transport(&[("small_cargo", 1)]);
    // Fuel is 1 + round(1.149) = 2, which leaves 4,998.
    flight.cargo = Resources::new(4_998, 0, 0);
    assert_eq!(flight.plan().unwrap().base.usable_cargo_capacity, 4_998);
    flight.cargo = Resources::new(4_998, 1, 0);
    assert!(flight.plan().unwrap_err().0.contains("usable capacity"));
}

#[test]
fn impossible_fleets_are_refused() {
    let message = |ships: &[(&str, i64)]| Flight::transport(ships).plan().unwrap_err().0;
    assert!(message(&[]).contains("no ships"));
    assert!(message(&[("fighter", 1)]).contains("unknown unit"));
    assert!(message(&[("solar_satellite", 1)]).contains("cannot participate"));
    assert!(message(&[("rocket_launcher", 1)]).contains("not a ship"));
    assert!(message(&[("cruiser", 0)]).contains("bounds"));
    assert!(message(&[("cruiser", 1), ("Cruiser", 1)]).contains("twice"));

    let mut flight = Flight::transport(&[("cruiser", 1)]);
    flight.to = (10, 1, 1);
    assert!(flight.plan().is_err());
    flight.to = (1, 1, 2);
    flight.settings.planning = FleetPlanningConfig {
        universe_speed: 0,
        ..FleetPlanningConfig::default()
    };
    assert!(flight.plan().is_err());
    assert!(Flight::transport(&[("cruiser", 1)])
        .drives(0, -1, 0)
        .plan()
        .is_err());
}

#[test]
fn a_plan_records_its_inputs_and_survives_storage() {
    let plan = Flight::transport(&[("small_cargo", 3)])
        .drives(4, 2, 1)
        .plan()
        .unwrap();
    assert_eq!(plan.applied_drives.combustion, 4);
    let json = serde_json::to_value(&plan).unwrap();
    assert_eq!(json["travelTimeSeconds"], plan.base.travel_time_seconds);
    assert_eq!(json["appliedDrives"]["impulse"], 2);
    assert_eq!(serde_json::from_value::<MissionPlan>(json).unwrap(), plan);
}

#[test]
fn the_largest_accepted_fleet_does_not_overflow() {
    let ships: Vec<(&str, i64)> = Unit::ALL
        .iter()
        .filter(|unit| unit.spec().is_mobile())
        .map(|unit| (unit.key(), 1_000_000_000))
        .collect();
    let mut flight = Flight::transport(&ships);
    flight.to = (9, 499, 15);
    assert!(flight.plan().unwrap().base.fuel_required > 0);
    flight.settings.planning.fuel_multiplier_milli = 100_000;
    flight.settings.planning.cargo_multiplier_milli = 100_000;
    // Either answer is fine; a wrapped or negative amount is not.
    if let Ok(plan) = flight.plan() {
        assert!(plan.base.fuel_required > 0 && plan.base.cargo_capacity > 0);
    }
}

#[test]
fn specialist_ships_support_their_missions_but_excavators_stay_home() {
    let mut flight = Flight::transport(&[("salvager", 2)]).drives(0, 0, 6);
    flight.mission = FleetMissionType::Harvest;
    flight.kind = FleetTargetKind::Debris;
    let plan = flight.plan().unwrap();
    assert_eq!(plan.base.fleet_speed, 18_200);
    assert_eq!(plan.base.cargo_capacity, 24_000);
    flight.ships = fleet(&[("surveyor", 1)]);
    assert!(flight.plan().is_err());
    flight.mission = FleetMissionType::Expedition;
    flight.kind = FleetTargetKind::ExpeditionSlot;
    flight.to = (1, 1, 16);
    let plan = flight.drives(0, 5, 0).plan().unwrap();
    assert_eq!(plan.base.fleet_speed, 36_000);
    assert_eq!(plan.base.cargo_capacity, 6_500);
    let mixed = Flight::transport(&[("excavator", 1), ("surveyor", 1)]);
    assert!(mixed.plan().unwrap_err().0.contains("cannot participate"));
    assert_eq!(mixed.ships.min_speed(), 0.0);
}
