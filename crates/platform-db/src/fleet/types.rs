//! Fleet types and the row, location and error helpers its modules share.

use std::collections::BTreeMap;
use std::fmt;
use std::sync::OnceLock;

use game_economy::Unit;
use game_fleet::{Coordinates, FleetMissionType, FleetTargetKind};
use sha2::{Digest, Sha256};
use tokio_postgres::error::SqlState;

use crate::{DbResult, MergeAnnouncement, UniversePlayAccess};

pub(crate) const SHIP_TYPES: [&str; 15] = [
    "small_cargo",
    "large_cargo",
    "light_fighter",
    "heavy_fighter",
    "cruiser",
    "battleship",
    "battlecruiser",
    "bomber",
    "destroyer",
    "deathstar",
    "recycler",
    "espionage_probe",
    "colony_ship",
    "salvager",
    "surveyor",
];
/// Stands on a planet or moon and fights, but cannot fly.
pub(crate) const SOLAR_SATELLITE: &str = "solar_satellite";
pub(crate) const DEFENSE_TYPES: [&str; 8] = [
    "rocket_launcher",
    "light_laser",
    "heavy_laser",
    "gauss_cannon",
    "ion_cannon",
    "plasma_turret",
    "small_shield_dome",
    "large_shield_dome",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FleetSourceKind {
    Planet,
    Moon,
}

impl FleetSourceKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Planet => "planet",
            Self::Moon => "moon",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FleetLaunchInput {
    pub user_id: String,
    pub universe_id: i64,
    pub command_id: String,
    pub mission_type: String,
    pub source_kind: FleetSourceKind,
    /// A moon source still records its parent planet as the durable origin.
    pub origin_planet_id: String,
    pub origin_moon_id: Option<String>,
    pub target_kind: String,
    pub target_galaxy: i32,
    pub target_system: i32,
    pub target_position: i32,
    pub acs_group_id: Option<i32>,
    pub ships: BTreeMap<String, i64>,
    pub cargo_metal: i64,
    pub cargo_crystal: i64,
    pub cargo_deuterium: i64,
    pub speed_percent: i32,
    /// Time at the target, for joint defence and expeditions. Every other
    /// mission must use zero.
    pub hold_seconds: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FleetWriteError {
    NotFound,
    IdempotencyConflict,
    Restricted,
    /// IDN-005: joint attacks and help for others need a verified address.
    EmailUnverified,
    AccountTooNew(i64),
    VacationMode,
    /// A merge of the universe is announced: nothing new starts.
    UniverseMerging(Box<MergeAnnouncement>),
    /// The universe left play after the request was let in.
    UniverseNotOnline(Box<UniversePlayAccess>),
    Invalid(String),
    TargetProtected,
    FleetSlotsExhausted,
    /// Too many launches of this kind; the next one is possible after this time.
    RateLimited {
        retry_after_seconds: i64,
    },
    InsufficientShips,
    InsufficientResources,
    Retryable(String),
    Database(String),
}

/// Said by fleets, trades, the treasury and missiles alike.
pub(crate) const UNIVERSE_MERGING: &str =
    "This universe will be merged soon. No new fleets, trades or missiles can start";

pub(crate) const UNIVERSE_NOT_ONLINE: &str = "the universe is not online";

impl FleetWriteError {
    pub fn is_retryable(&self) -> bool {
        matches!(self, Self::Retryable(_))
    }
}

impl fmt::Display for FleetWriteError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotFound => formatter.write_str("fleet source or target was not found"),
            Self::IdempotencyConflict => {
                formatter.write_str("command id was already used with a different launch request")
            }
            Self::Restricted => formatter.write_str("account is restricted from fleet actions"),
            Self::AccountTooNew(seconds) => {
                write!(formatter, "Attacking unlocks in {seconds} seconds")
            }
            Self::EmailUnverified => {
                formatter.write_str("verify your email address before you join others")
            }
            Self::UniverseMerging(_) => formatter.write_str(UNIVERSE_MERGING),
            Self::UniverseNotOnline(_) => formatter.write_str(UNIVERSE_NOT_ONLINE),
            Self::VacationMode => formatter.write_str("vacation mode blocks fleet actions"),
            Self::Invalid(message) | Self::Retryable(message) | Self::Database(message) => {
                formatter.write_str(message)
            }
            Self::TargetProtected => formatter.write_str("target is protected from this mission"),
            Self::FleetSlotsExhausted => formatter.write_str("no fleet slots are available"),
            Self::RateLimited {
                retry_after_seconds,
            } => write!(
                formatter,
                "launch limit reached; try again in {retry_after_seconds} seconds"
            ),
            Self::InsufficientShips => formatter.write_str("source has insufficient ships"),
            Self::InsufficientResources => {
                formatter.write_str("source has insufficient resources or fuel")
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FleetMissionRow {
    pub id: String,
    pub universe_id: i64,
    pub user_id: String,
    pub command_id: String,
    pub mission_type: String,
    pub status: String,
    pub origin_kind: String,
    /// `None` once that planet has been abandoned, as are the other ids.
    pub origin_planet_id: Option<String>,
    pub origin_moon_id: Option<String>,
    pub origin_galaxy: i32,
    pub origin_system: i32,
    pub origin_position: i32,
    pub target_kind: String,
    pub target_planet_id: Option<String>,
    pub target_moon_id: Option<String>,
    pub target_galaxy: i32,
    pub target_system: i32,
    pub target_position: i32,
    pub acs_group_id: Option<i32>,
    pub departed_at_unix: i64,
    pub arrives_at_unix: i64,
    pub returns_at_unix: i64,
    pub phase_due_at_unix: i64,
    pub distance: i32,
    pub fleet_speed: i64,
    pub duration_seconds: i64,
    pub hold_seconds: i64,
    pub movement_fuel_consumed: i64,
    pub holding_fuel_consumed: i64,
    pub fuel_consumed: i64,
    pub cargo_capacity: i64,
    pub applied_universe_speed: i32,
    pub applied_speed_percent: i32,
    pub applied_fuel_multiplier_milli: i32,
    pub applied_cargo_multiplier_milli: i32,
    pub cargo_metal: i64,
    pub cargo_crystal: i64,
    pub cargo_deuterium: i64,
    pub recalled_at_unix: Option<i64>,
    pub arrival_resolved_at_unix: Option<i64>,
    pub hold_resolved_at_unix: Option<i64>,
    pub return_resolved_at_unix: Option<i64>,
    pub terminal_at_unix: Option<i64>,
    pub result: serde_json::Value,
    pub ships: BTreeMap<String, i64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FleetMissionEventRow {
    pub sequence: i32,
    pub event_key: String,
    pub event_type: String,
    pub phase_generation: i32,
    pub actor_user_id: Option<String>,
    pub payload: serde_json::Value,
    pub occurred_at_unix: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FleetLaunchResult {
    pub mission: FleetMissionRow,
    pub idempotent_replay: bool,
}

/// What a launch would do, from the calculation the launch itself uses.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FleetPreview {
    pub black_hole_percent: Option<u8>,
    /// Server time the other times are counted from.
    pub now_unix: i64,
    pub arrives_at_unix: i64,
    /// `None` for a mission that does not come back.
    pub returns_at_unix: Option<i64>,
    /// For a joint attack: the last moment at which this fleet is still accepted
    /// (ACS-003).
    pub latest_departure_unix: Option<i64>,
    pub distance: i32,
    pub fleet_speed: i64,
    pub duration_seconds: i64,
    pub hold_seconds: i64,
    pub fuel_required: i64,
    pub cargo_capacity: i64,
    /// Space left after the fuel and the cargo of this order.
    pub free_cargo: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FleetMissionClaim {
    pub fleet_id: i32,
    pub universe_id: i64,
    pub user_id: i32,
    pub phase: String,
    pub generation: i32,
    pub claim_attempt: i64,
    pub target_kind: String,
    pub target_planet_id: Option<i32>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FleetProcessResult {
    pub arrivals: usize,
    pub returns: usize,
    pub skipped: usize,
    pub failed: usize,
    /// Fleets sent home, or held back, because their attempts were used up.
    pub gave_up: usize,
    /// What went wrong, one line per failure, for the operator's log only.
    pub errors: Vec<String>,
    pub fleet_ids: Vec<String>,
}

#[derive(Debug, Clone)]
pub(crate) struct LocationState {
    pub(crate) kind: FleetSourceKind,
    pub(crate) planet_id: i32,
    pub(crate) moon_id: Option<i32>,
    pub(crate) owner_id: i32,
    pub(crate) coordinates: Coordinates,
    pub(crate) metal: i64,
    pub(crate) crystal: i64,
    pub(crate) deuterium: i64,
    pub(crate) ships: BTreeMap<String, i64>,
    pub(crate) solar_satellites: i64,
    pub(crate) excavators: i64,
    pub(crate) defenses: BTreeMap<String, i64>,
    pub(crate) moon_diameter: Option<i32>,
    pub(crate) owner_score: i64,
    pub(crate) owner_restricted: bool,
    pub(crate) owner_vacation: bool,
}

#[derive(Debug)]
pub(crate) struct ClaimedMission {
    pub(crate) id: i32,
    pub(crate) universe_id: i64,
    pub(crate) user_id: i32,
    pub(crate) mission_type: FleetMissionType,
    pub(crate) status: String,
    pub(crate) origin_kind: String,
    pub(crate) origin_planet_id: i32,
    pub(crate) origin_moon_id: Option<i32>,
    pub(crate) origin_galaxy: i32,
    pub(crate) origin_system: i32,
    pub(crate) origin_position: i32,
    pub(crate) target_kind: FleetTargetKind,
    pub(crate) target_planet_id: Option<i32>,
    pub(crate) target_moon_id: Option<i32>,
    /// Owner of the target at launch. Unknown for some fleets launched before
    /// migration 122.
    pub(crate) target_owner_id: Option<i32>,
    pub(crate) target_galaxy: i32,
    pub(crate) target_system: i32,
    pub(crate) target_position: i32,
    pub(crate) acs_group_id: Option<i32>,
    pub(crate) hold_seconds: i64,
    pub(crate) cargo_multiplier_milli: i32,
    pub(crate) cargo_metal: i64,
    pub(crate) cargo_crystal: i64,
    pub(crate) cargo_deuterium: i64,
    pub(crate) holds_until_unix: i64,
    pub(crate) generation: i32,
    pub(crate) claim_attempt: i64,
    pub(crate) resolution_seed: [u8; 32],
    pub(crate) ships: BTreeMap<String, i64>,
    /// See [`ClaimedMission::leaves_with`].
    pub(crate) new_cargo: OnceLock<[i64; 3]>,
}

impl ClaimedMission {
    /// The cargo after this phase. It is stored together with the end of the
    /// phase: a row that one transaction changes twice is checked against the
    /// places it refers to, and to wait for those now, with others locked, can
    /// be a deadlock.
    pub(crate) fn leaves_with(&self, cargo: [i64; 3]) -> DbResult<()> {
        self.new_cargo
            .set(cargo)
            .map_err(|_| "the cargo of a fleet was settled twice".to_string())
    }
}

#[derive(Debug)]
pub(crate) enum ArrivalDisposition {
    /// Home at the planned time. A one-way mission has none and flies the same
    /// distance back from now.
    Returning(serde_json::Value),
    Holding(serde_json::Value),
    Completed(serde_json::Value),
    Destroyed(serde_json::Value),
}

/// Position for notifications. It says nothing about the fleet itself.
pub(crate) fn position_json(kind: &str, coordinates: &Coordinates) -> serde_json::Value {
    serde_json::json!({
        "kind": kind,
        "galaxy": coordinates.galaxy,
        "system": coordinates.system,
        "position": coordinates.position
    })
}

pub(crate) fn mission_origin_json(mission: &ClaimedMission) -> serde_json::Value {
    position_json(
        &mission.origin_kind,
        &Coordinates::new(
            mission.origin_galaxy,
            mission.origin_system,
            mission.origin_position,
        ),
    )
}

pub(crate) fn mission_target_json(mission: &ClaimedMission) -> serde_json::Value {
    position_json(
        mission.target_kind.as_str(),
        &Coordinates::new(
            mission.target_galaxy,
            mission.target_system,
            mission.target_position,
        ),
    )
}

/// Hold space of the fleet's ships, or of the given ones, with the multiplier
/// they were launched with.
pub(crate) fn hold_of<'a>(
    mission: &ClaimedMission,
    ships: impl IntoIterator<Item = (&'a String, &'a i64)>,
) -> DbResult<i64> {
    let ships = ships
        .into_iter()
        .map(|(name, count)| {
            Unit::parse(name)
                .map(|unit| (unit, *count))
                .map_err(|error| error.to_string())
        })
        .collect::<DbResult<Vec<_>>>()?;
    let multiplier = u32::try_from(mission.cargo_multiplier_milli)
        .map_err(|_| "persisted cargo multiplier is negative".to_string())?;
    Ok(game_combat::hold_space(ships, multiplier))
}

/// Metal, crystal and deuterium that still fit after a loss of ships. What does
/// not fit went down with them, in proportion to what was aboard.
pub(crate) fn cargo_that_fits(cargo: [i64; 3], capacity: i64) -> [i64; 3] {
    let loaded = cargo.iter().map(|amount| i128::from(*amount)).sum::<i128>();
    let capacity = i128::from(capacity.max(0));
    if loaded <= capacity {
        return cargo;
    }
    cargo.map(|amount| (i128::from(amount) * capacity / loaded) as i64)
}

/// First eight bytes of a phase seed, for generators that take a number.
pub(crate) fn short_phase_seed(mission: &ClaimedMission, domain: &[u8]) -> u64 {
    let mut bytes = [0_u8; 8];
    bytes.copy_from_slice(&derive_phase_seed(mission, domain)[..8]);
    u64::from_le_bytes(bytes)
}

pub(crate) fn derive_phase_seed(mission: &ClaimedMission, domain: &[u8]) -> [u8; 32] {
    let mut hasher = Sha256::new();
    hasher.update(b"universus-fleet-resolution-v1\0");
    fingerprint_field(&mut hasher, &mission.resolution_seed);
    fingerprint_field(&mut hasher, &mission.id.to_be_bytes());
    fingerprint_field(&mut hasher, &mission.generation.to_be_bytes());
    fingerprint_field(&mut hasher, domain);
    hasher.finalize().into()
}

pub(crate) fn fingerprint_field(hasher: &mut Sha256, value: &[u8]) {
    hasher.update((value.len() as u64).to_be_bytes());
    hasher.update(value);
}

pub(crate) fn location_ship_select(alias: &str) -> String {
    SHIP_TYPES
        .iter()
        .map(|ship_type| format!("COALESCE({alias}.{ship_type}, 0)::BIGINT AS {ship_type}"))
        .collect::<Vec<_>>()
        .join(", ")
}

pub(crate) fn location_defense_select(alias: &str) -> String {
    DEFENSE_TYPES
        .iter()
        .map(|defense_type| {
            format!("COALESCE({alias}.{defense_type}, 0)::BIGINT AS {defense_type}")
        })
        .collect::<Vec<_>>()
        .join(", ")
}

pub(crate) fn map_location_row(kind: FleetSourceKind, row: &tokio_postgres::Row) -> LocationState {
    LocationState {
        kind,
        planet_id: row.get("planet_id"),
        moon_id: row.get("moon_id"),
        owner_id: row.get("user_id"),
        coordinates: Coordinates::new(row.get("galaxy"), row.get("system"), row.get("position")),
        metal: row.get("metal"),
        crystal: row.get("crystal"),
        deuterium: row.get("deuterium"),
        ships: SHIP_TYPES
            .iter()
            .map(|ship_type| (ship_type.to_string(), row.get::<_, i64>(*ship_type)))
            .collect(),
        solar_satellites: row.get(SOLAR_SATELLITE),
        excavators: row.get("excavator"),
        defenses: DEFENSE_TYPES
            .iter()
            .map(|defense_type| (defense_type.to_string(), row.get::<_, i64>(*defense_type)))
            .collect(),
        moon_diameter: row.get("moon_diameter"),
        owner_score: row.get("owner_score"),
        owner_restricted: row.get("owner_restricted"),
        owner_vacation: row.get("owner_vacation"),
    }
}

pub(crate) fn location_table_and_id(
    source: &LocationState,
) -> Result<(&'static str, i32), FleetWriteError> {
    match source.kind {
        FleetSourceKind::Planet => Ok(("planets", source.planet_id)),
        FleetSourceKind::Moon => source
            .moon_id
            .map(|moon_id| ("moons", moon_id))
            .ok_or(FleetWriteError::NotFound),
    }
}

pub(crate) fn map_fleet_db_error(error: tokio_postgres::Error) -> FleetWriteError {
    if matches!(
        error.code(),
        Some(&SqlState::T_R_DEADLOCK_DETECTED | &SqlState::T_R_SERIALIZATION_FAILURE)
    ) {
        FleetWriteError::Retryable(db_error_text(error))
    } else {
        FleetWriteError::Database(db_error_text(error))
    }
}

/// Whether a described database error, from here or from the settling of a
/// planet, only means that the same work should be done again: a deadlock, a
/// conflict of transactions or a lock that was not free.
pub(crate) fn is_transient(error: &str) -> bool {
    [
        SqlState::T_R_DEADLOCK_DETECTED,
        SqlState::T_R_SERIALIZATION_FAILURE,
        SqlState::LOCK_NOT_AVAILABLE,
    ]
    .iter()
    .any(|state| {
        let code = state.code();
        error.contains(&format!("database error {code}:")) || error.contains(&format!("({code})"))
    })
}

/// The driver's own text is only "db error". This adds the server's message and
/// code, but not its detail line, which can quote stored values.
pub(crate) fn db_error_text(error: tokio_postgres::Error) -> String {
    match error.as_db_error() {
        Some(server) => format!(
            "database error {}: {}",
            server.code().code(),
            server.message()
        ),
        None => error.to_string(),
    }
}

pub(crate) fn parse_i32(value: &str) -> Result<i32, FleetWriteError> {
    value.parse::<i32>().map_err(|_| FleetWriteError::NotFound)
}

pub(crate) fn parse_optional_i32(value: &str) -> Option<i32> {
    value.parse::<i32>().ok()
}

#[cfg(test)]
mod tests {
    use super::cargo_that_fits;

    #[test]
    fn cargo_shrinks_with_the_hold_and_never_grows() {
        assert_eq!(cargo_that_fits([10, 20, 30], 60), [10, 20, 30]);
        assert_eq!(cargo_that_fits([10, 20, 30], 30), [5, 10, 15]);
        assert_eq!(cargo_that_fits([1, 1, 1], 2), [0, 0, 0]);
        assert_eq!(cargo_that_fits([10, 20, 30], 0), [0, 0, 0]);
        let huge = cargo_that_fits([i64::MAX, i64::MAX, i64::MAX], i64::MAX);
        assert!(huge.iter().map(|part| i128::from(*part)).sum::<i128>() <= i128::from(i64::MAX));
    }
}
