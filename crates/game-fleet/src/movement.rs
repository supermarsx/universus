//! Fleet movement with drive research and the classic flight constant.
//!
//! [`plan_mission`] replaces [`crate::plan_authoritative_mission`], which takes
//! ten times too long and ignores drives. Both stay until the fleet repository
//! has moved over.
//!
//! The formulas are OGame's (decision D1), confirmed against the
//! `alaingilbert/ogame` client library and the `2Moons` server:
//!
//! * duration = (10 + 3,500 / p * sqrt(10 * distance / slowest speed)) / speed
//! * fuel = 1 + round(sum of n * f * distance / 35,000 * (p * r + 1)^2)
//!
//! where `p` is the chosen speed (1.0 = 100%) and `r` is
//! `sqrt(slowest speed / this ship's speed)`: faster ships in a mixed fleet
//! throttle back and burn less. Only addition, multiplication, division and
//! square root are used, which IEEE 754 rounds identically on every platform.

use game_economy::{Drive, Unit, UnitClass};
use serde::{Deserialize, Serialize};

use crate::{
    calculate_distance, checked_i128_to_i64, require_mission_ship, validate_planning_bounds,
    validate_route_and_cargo, AuthoritativeMissionPlan, Coordinates, FleetComposition,
    FleetMissionType, FleetPlanningConfig, FleetTargetKind, MissionPlanningError, Resources,
    MAX_AUTHORITATIVE_SHIPS_PER_TYPE, MAX_AUTHORITATIVE_TRAVEL_SECONDS,
};

/// Moon destruction missions take at least this long one way (moon spec 6).
pub const MIN_DESTROY_FLIGHT_SECONDS: i64 = 30 * 60;

/// Longest time a fleet may wait at its target.
pub const MAX_HOLD_SECONDS: i64 = 48 * 60 * 60;

/// The owner's drive research at launch.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DriveLevels {
    pub combustion: i32,
    pub impulse: i32,
    pub hyperspace: i32,
}

impl DriveLevels {
    pub const fn level(self, drive: Drive) -> i32 {
        match drive {
            Drive::Combustion => self.combustion,
            Drive::Impulse => self.impulse,
            Drive::Hyperspace => self.hyperspace,
        }
    }
}

/// Server settings for a flight. Multipliers are in thousandths: 1,000 = 1.0x.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MovementSettings {
    /// Universe speed, chosen speed, fuel and cargo multipliers, map bounds and
    /// hold time. `hold_seconds` is also allowed for expeditions here.
    pub planning: FleetPlanningConfig,
    /// Divides flight time, together with the universe speed.
    pub fleet_speed_multiplier_milli: i32,
    /// Multiplies every ship's own speed, so flight time falls with its root.
    pub ship_speed_multiplier_milli: i32,
    pub min_destroy_flight_seconds: i64,
}

impl Default for MovementSettings {
    fn default() -> Self {
        Self {
            planning: FleetPlanningConfig::default(),
            fleet_speed_multiplier_milli: 1_000,
            ship_speed_multiplier_milli: 1_000,
            min_destroy_flight_seconds: MIN_DESTROY_FLIGHT_SECONDS,
        }
    }
}

/// What the player asked for. The server supplies everything else.
#[derive(Debug, Clone, Copy)]
pub struct MissionRequest<'a> {
    pub mission_type: FleetMissionType,
    pub target_kind: FleetTargetKind,
    pub origin: &'a Coordinates,
    pub target: &'a Coordinates,
    pub composition: &'a FleetComposition,
    pub cargo: &'a Resources,
}

/// A complete flight plan, with the inputs that produced it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MissionPlan {
    #[serde(flatten)]
    pub base: AuthoritativeMissionPlan,
    pub applied_drives: DriveLevels,
    pub applied_fleet_speed_multiplier_milli: i32,
    pub applied_ship_speed_multiplier_milli: i32,
}

/// How one ship type flies at given drive levels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShipMovement {
    pub drive: Drive,
    pub speed: i64,
    pub fuel: i64,
}

fn invalid(message: impl Into<String>) -> MissionPlanningError {
    MissionPlanningError(message.into())
}

/// Speed and fuel of one ship type. When several engines are available the
/// fastest is used, so research never slows a ship down.
pub fn ship_movement(
    unit: Unit,
    drives: DriveLevels,
    ship_speed_multiplier_milli: i32,
) -> Result<ShipMovement, MissionPlanningError> {
    if [drives.combustion, drives.impulse, drives.hyperspace]
        .iter()
        .any(|level| !(0..=1_000).contains(level))
        || !(1..=100_000).contains(&ship_speed_multiplier_milli)
    {
        return Err(invalid("drive level or ship speed is out of range"));
    }
    unit.spec()
        .engines
        .iter()
        .filter(|engine| drives.level(engine.drive) >= engine.min_level)
        .map(|engine| {
            let percent =
                100 + engine.drive.percent_per_level() * i64::from(drives.level(engine.drive));
            ShipMovement {
                drive: engine.drive,
                speed: (engine.base_speed * percent * i64::from(ship_speed_multiplier_milli)
                    / 100_000)
                    .max(1),
                fuel: engine.fuel,
            }
        })
        .max_by_key(|movement| movement.speed)
        .ok_or_else(|| invalid(format!("{unit} cannot participate in a moving fleet")))
}

/// Distance between two places. A planet, its moon and its debris field share
/// coordinates and are 5 apart, where [`calculate_distance`] says 1,000.
pub fn flight_distance(origin: &Coordinates, target: &Coordinates) -> i32 {
    if origin == target {
        return 5;
    }
    calculate_distance(
        origin.galaxy,
        origin.system,
        origin.position,
        target.galaxy,
        target.system,
        target.position,
    )
}

/// One-way flight time in seconds, to the nearest second and at least 1.
///
/// `speed_percent` and `fleet_speed` must be positive.
fn flight_seconds(distance: i32, fleet_speed: i64, speed_percent: i32, time_divisor: f64) -> f64 {
    let root = (f64::from(distance) * 10.0 / fleet_speed as f64).sqrt();
    ((10.0 + 350_000.0 / f64::from(speed_percent) * root) / time_divisor)
        .round()
        .max(1.0)
}

/// Work out a flight from the server's own data. Rejects unknown ships, ships
/// that cannot fly, targets the mission does not allow, places outside the
/// universe and cargo that does not fit beside the fuel.
pub fn plan_mission(
    request: MissionRequest<'_>,
    drives: DriveLevels,
    settings: MovementSettings,
) -> Result<MissionPlan, MissionPlanningError> {
    let config = settings.planning;
    validate_planning_bounds(request.mission_type, request.target_kind, config)?;
    if !(1..=1_000_000).contains(&settings.fleet_speed_multiplier_milli)
        || !(0..=MAX_AUTHORITATIVE_TRAVEL_SECONDS).contains(&settings.min_destroy_flight_seconds)
    {
        return Err(invalid(
            "fleet planning configuration is outside supported bounds",
        ));
    }
    match request.mission_type {
        FleetMissionType::AcsDefend if !(60..=MAX_HOLD_SECONDS).contains(&config.hold_seconds) => {
            return Err(invalid(
                "ACS defense hold time must be between 60 seconds and 48 hours",
            ));
        }
        FleetMissionType::Expedition if !(0..=MAX_HOLD_SECONDS).contains(&config.hold_seconds) => {
            return Err(invalid(
                "expedition hold time must be between 0 and 48 hours",
            ));
        }
        FleetMissionType::AcsDefend | FleetMissionType::Expedition => {}
        _ if config.hold_seconds != 0 => {
            return Err(invalid(
                "hold time is only valid for ACS defense and expedition missions",
            ));
        }
        _ => {}
    }
    let cargo_total = validate_route_and_cargo(
        request.target_kind,
        request.origin,
        request.target,
        request.cargo,
        config,
    )?;

    // The catalogue is small and dense. Slots in enum order retain the exact
    // order of floating-point additions without building a tree per preview.
    let mut ships = [None; Unit::ALL.len()];
    let mut fleet_speed = i64::MAX;
    for (name, &count) in &request.composition.ships {
        let unit = Unit::parse(name).map_err(|error| invalid(error.to_string()))?;
        if unit.class() != UnitClass::Ship {
            return Err(invalid(format!("{unit} is not a ship")));
        }
        if !(1..=MAX_AUTHORITATIVE_SHIPS_PER_TYPE).contains(&count) {
            return Err(invalid(format!(
                "ship count for {unit} is outside supported bounds"
            )));
        }
        let movement = ship_movement(unit, drives, settings.ship_speed_multiplier_milli)?;
        if ships[unit as usize].replace((count, movement)).is_some() {
            return Err(invalid(format!("{unit} is listed twice")));
        }
        fleet_speed = fleet_speed.min(movement.speed);
    }
    if request.composition.ships.is_empty() {
        return Err(invalid("fleet has no ships"));
    }
    require_mission_ship(request.mission_type, request.composition)?;

    let distance = flight_distance(request.origin, request.target);
    let time_divisor = f64::from(config.universe_speed)
        * (f64::from(settings.fleet_speed_multiplier_milli) / 1_000.0);
    let seconds = flight_seconds(distance, fleet_speed, config.speed_percent, time_divisor);
    if seconds > MAX_AUTHORITATIVE_TRAVEL_SECONDS as f64 {
        return Err(invalid("fleet travel duration is outside supported bounds"));
    }
    let mut travel_time_seconds = seconds as i64;
    if request.mission_type == FleetMissionType::Destroy {
        travel_time_seconds = travel_time_seconds.max(settings.min_destroy_flight_seconds);
    }

    let chosen_speed = f64::from(config.speed_percent) / 100.0;
    let fuel_multiplier = f64::from(config.fuel_multiplier_milli) / 1_000.0;
    let mut burn = 0.0_f64;
    let mut fuel_rate = 0_i128;
    let mut hold = 0_i128;
    for (unit, slot) in Unit::ALL.iter().zip(&ships) {
        let Some((count, movement)) = slot else {
            continue;
        };
        let consumption = i128::from(movement.fuel) * i128::from(*count);
        let throttle = 1.0 + chosen_speed * (fleet_speed as f64 / movement.speed as f64).sqrt();
        burn += consumption as f64 * fuel_multiplier * f64::from(distance) / 35_000.0
            * throttle
            * throttle;
        fuel_rate += consumption;
        hold += i128::from(unit.spec().cargo) * i128::from(*count);
    }
    // The largest accepted fleets and multipliers can pass 2^63.
    let movement_fuel = 1.0 + burn.round();
    if movement_fuel >= i64::MAX as f64 {
        return Err(invalid("fleet calculation exceeds i64"));
    }
    let movement_fuel_required = movement_fuel as i64;
    // Waiting costs a tenth of the consumption figure per hour.
    let holding_fuel_required = if config.hold_seconds > 0 {
        checked_i128_to_i64(
            fuel_rate * i128::from(config.fuel_multiplier_milli) * i128::from(config.hold_seconds)
                / (1_000 * 10 * 3_600),
        )?
        .max(1)
    } else {
        0
    };
    let fuel_required = movement_fuel_required
        .checked_add(holding_fuel_required)
        .ok_or_else(|| invalid("fleet fuel overflow"))?;
    let cargo_capacity =
        checked_i128_to_i64(hold * i128::from(config.cargo_multiplier_milli) / 1_000)?;
    let usable_cargo_capacity = cargo_capacity.saturating_sub(fuel_required).max(0);
    if cargo_total > usable_cargo_capacity {
        return Err(invalid(format!(
            "fleet cargo exceeds usable capacity of {usable_cargo_capacity}"
        )));
    }

    Ok(MissionPlan {
        base: AuthoritativeMissionPlan {
            distance,
            fleet_speed,
            travel_time_seconds,
            fuel_required,
            movement_fuel_required,
            holding_fuel_required,
            cargo_capacity,
            usable_cargo_capacity,
            applied_max_galaxies: config.max_galaxies,
            applied_max_systems: config.max_systems,
            applied_max_positions: config.max_positions,
            applied_universe_speed: config.universe_speed,
            applied_speed_percent: config.speed_percent,
            applied_fuel_multiplier_milli: config.fuel_multiplier_milli,
            applied_cargo_multiplier_milli: config.cargo_multiplier_milli,
            applied_hold_seconds: config.hold_seconds,
        },
        applied_drives: drives,
        applied_fleet_speed_multiplier_milli: settings.fleet_speed_multiplier_milli,
        applied_ship_speed_multiplier_milli: settings.ship_speed_multiplier_milli,
    })
}
