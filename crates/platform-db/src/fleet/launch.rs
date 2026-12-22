//! Fleet launch: validation, locking, deduction and idempotency.

use std::collections::{BTreeMap, HashMap};

use game_fleet::{
    plan_authoritative_mission, Coordinates, FleetComposition, FleetMissionType, FleetTargetKind,
    Resources,
};
use rand::rngs::OsRng;
use rand::RngCore;
use sha2::{Digest, Sha256};
use tokio_postgres::error::SqlState;
use tokio_postgres::types::Json;
use tokio_postgres::Transaction;

use super::config::{load_fleet_server_config, FleetServerConfig};
use super::notices::{append_fleet_event, notify_player, Notice, NoticeSubject};
use super::types::{
    fingerprint_field, location_defense_select, location_ship_select, location_table_and_id,
    map_fleet_db_error, map_location_row, parse_i32, position_json, FleetLaunchInput,
    FleetLaunchResult, FleetSourceKind, FleetWriteError, LocationState, SHIP_TYPES,
};
use crate::Database;

const MAX_COMMAND_ID_BYTES: usize = 128;

#[derive(Debug, Clone)]
struct AccountState {
    user_id: i32,
    universe_id: i64,
    alliance_id: Option<i32>,
    score: i64,
    computer_technology: i32,
    astrophysics: i32,
}

impl Database {
    pub async fn launch_fleet(
        &self,
        input: FleetLaunchInput,
    ) -> Result<FleetLaunchResult, FleetWriteError> {
        let normalized = normalize_launch_input(input)?;
        // Planet lazy accrual is materialized before the launch transaction;
        // the transaction then locks and rechecks the exact resulting balance.
        if normalized.source_kind == FleetSourceKind::Planet {
            self.gameplay_planet_for_user(&normalized.user_id, &normalized.origin_planet_id)
                .await
                .map_err(FleetWriteError::Database)?
                .ok_or(FleetWriteError::NotFound)?;
        }
        let fingerprint = launch_request_fingerprint(&normalized);
        let mut client = self
            .pool
            .get()
            .await
            .map_err(|error| FleetWriteError::Database(error.to_string()))?;
        let transaction = client.transaction().await.map_err(map_fleet_db_error)?;
        let account = lock_launch_account(&transaction, &normalized).await?;

        if let Some(existing) = find_idempotent_mission(
            &transaction,
            account.universe_id,
            account.user_id,
            &normalized.command_id,
            &fingerprint,
        )
        .await?
        {
            transaction.commit().await.map_err(map_fleet_db_error)?;
            let mission = self
                .fleet_mission_for_user(
                    &account.user_id.to_string(),
                    account.universe_id,
                    &existing.to_string(),
                )
                .await
                .map_err(FleetWriteError::Database)?
                .ok_or(FleetWriteError::NotFound)?;
            return Ok(FleetLaunchResult {
                mission,
                idempotent_replay: true,
            });
        }

        let config = load_fleet_server_config(&transaction, account.universe_id).await?;
        let source = lock_source_location(&transaction, &normalized, &account).await?;
        let mission_type = normalized
            .mission_type
            .parse::<FleetMissionType>()
            .map_err(FleetWriteError::Invalid)?;
        if matches!(
            mission_type,
            FleetMissionType::AcsAttack | FleetMissionType::AcsDefend | FleetMissionType::AcsJoin
        ) {
            return Err(FleetWriteError::Invalid(
                "ACS launch is disabled until group-atomic combat resolution is available"
                    .to_string(),
            ));
        }
        let target_kind = normalized
            .target_kind
            .parse::<FleetTargetKind>()
            .map_err(FleetWriteError::Invalid)?;
        let target = lock_and_validate_target(
            &transaction,
            &normalized,
            &account,
            mission_type,
            target_kind,
            &config,
        )
        .await?;

        ensure_fleet_slots(&transaction, &account, &source, &config).await?;
        ensure_source_inventory(&source, &normalized.ships)?;
        let composition = FleetComposition::from_map(
            normalized
                .ships
                .iter()
                .map(|(ship_type, count)| (ship_type.clone(), *count))
                .collect::<HashMap<_, _>>(),
        );
        let cargo = Resources::new(
            normalized.cargo_metal,
            normalized.cargo_crystal,
            normalized.cargo_deuterium,
        );
        let mut planning = config.planning;
        planning.speed_percent = normalized.speed_percent;
        planning.hold_seconds = normalized.hold_seconds;
        let plan = plan_authoritative_mission(
            mission_type,
            target_kind,
            &source.coordinates,
            &Coordinates::new(
                normalized.target_galaxy,
                normalized.target_system,
                normalized.target_position,
            ),
            &composition,
            &cargo,
            planning,
        )
        .map_err(|error| FleetWriteError::Invalid(error.0))?;
        ensure_source_resources(&source, &cargo, plan.fuel_required)?;

        deduct_launch_inventory(
            &transaction,
            &source,
            &normalized.ships,
            &cargo,
            plan.fuel_required,
        )
        .await?;

        let departure = transaction
            .query_one(
                "SELECT EXTRACT(EPOCH FROM clock_timestamp())::BIGINT AS now",
                &[],
            )
            .await
            .map_err(map_fleet_db_error)?
            .get::<_, i64>("now");
        let unadjusted_arrival = departure
            .checked_add(plan.travel_time_seconds)
            .ok_or_else(|| FleetWriteError::Invalid("fleet arrival overflow".to_string()))?;
        let (arrival, acs_schedule_generation) = reconcile_acs_rendezvous(
            &transaction,
            &normalized,
            &account,
            mission_type,
            unadjusted_arrival,
        )
        .await?;
        let one_way = mission_type == FleetMissionType::Deploy;
        let return_at = if one_way {
            arrival
        } else {
            arrival
                .checked_add(plan.applied_hold_seconds)
                .ok_or_else(|| FleetWriteError::Invalid("fleet hold overflow".to_string()))?
                .checked_add(plan.travel_time_seconds)
                .ok_or_else(|| FleetWriteError::Invalid("fleet return overflow".to_string()))?
        };
        let mut resolution_seed = [0_u8; 32];
        OsRng.fill_bytes(&mut resolution_seed);
        let ships_json = serde_json::to_value(&normalized.ships)
            .map_err(|error| FleetWriteError::Invalid(error.to_string()))?;
        let target_planet_id = target.as_ref().map(|location| location.planet_id);
        let target_moon_id = target.as_ref().and_then(|location| location.moon_id);

        let inserted = transaction
            .query_one(
                "INSERT INTO fleets
                    (user_id, universe_id, command_id, request_fingerprint, resolution_seed,
                     mission_type, origin_kind, origin_planet_id, origin_moon_id,
                     origin_galaxy, origin_system, origin_position,
                     target_kind, target_planet_id, target_moon_id,
                     target_galaxy, target_system, target_position, acs_group_id,
                     departure_time, arrival_time, return_time,
                     departed_at, unadjusted_arrives_at, arrives_at, returns_at, phase_due_at,
                     distance, fleet_speed, duration_seconds, hold_seconds,
                     movement_fuel_consumed, holding_fuel_consumed, fuel_consumed, cargo_capacity,
                     ships, cargo_metal, cargo_crystal, cargo_deuterium,
                     launched_cargo_metal, launched_cargo_crystal, launched_cargo_deuterium,
                     applied_universe_speed, applied_speed_percent,
                     applied_fuel_multiplier_milli, applied_cargo_multiplier_milli,
                     applied_max_galaxies, applied_max_systems, applied_max_positions,
                     acs_schedule_generation, status, result)
                 VALUES
                    ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12,
                     $13, $14, $15, $16, $17, $18, $19,
                     to_timestamp(($20::BIGINT)::DOUBLE PRECISION) AT TIME ZONE 'UTC',
                     to_timestamp(($22::BIGINT)::DOUBLE PRECISION) AT TIME ZONE 'UTC',
                     to_timestamp(($23::BIGINT)::DOUBLE PRECISION) AT TIME ZONE 'UTC',
                     to_timestamp(($20::BIGINT)::DOUBLE PRECISION),
                     to_timestamp(($21::BIGINT)::DOUBLE PRECISION),
                     to_timestamp(($22::BIGINT)::DOUBLE PRECISION),
                     to_timestamp(($23::BIGINT)::DOUBLE PRECISION),
                     to_timestamp(($22::BIGINT)::DOUBLE PRECISION),
                     $24, $25, $26, $27, $28, $29, $30, $31,
                     $32, $33, $34, $35, $33, $34, $35,
                     $36, $37, $38, $39, $40, $41, $42, $43,
                     'outbound', '{}'::jsonb)
                 RETURNING id",
                &[
                    &account.user_id,
                    &account.universe_id,
                    &normalized.command_id,
                    &&fingerprint[..],
                    &&resolution_seed[..],
                    &mission_type.as_str(),
                    &source.kind.as_str(),
                    &source.planet_id,
                    &source.moon_id,
                    &source.coordinates.galaxy,
                    &source.coordinates.system,
                    &source.coordinates.position,
                    &target_kind.as_str(),
                    &target_planet_id,
                    &target_moon_id,
                    &normalized.target_galaxy,
                    &normalized.target_system,
                    &normalized.target_position,
                    &normalized.acs_group_id,
                    &departure,
                    &unadjusted_arrival,
                    &arrival,
                    &return_at,
                    &plan.distance,
                    &plan.fleet_speed,
                    &plan.travel_time_seconds,
                    &plan.applied_hold_seconds,
                    &plan.movement_fuel_required,
                    &plan.holding_fuel_required,
                    &plan.fuel_required,
                    &plan.cargo_capacity,
                    &Json(&ships_json),
                    &cargo.metal,
                    &cargo.crystal,
                    &cargo.deuterium,
                    &plan.applied_universe_speed,
                    &plan.applied_speed_percent,
                    &plan.applied_fuel_multiplier_milli,
                    &plan.applied_cargo_multiplier_milli,
                    &plan.applied_max_galaxies,
                    &plan.applied_max_systems,
                    &plan.applied_max_positions,
                    &acs_schedule_generation,
                ],
            )
            .await
            .map_err(map_fleet_insert_error)?;
        let fleet_id = inserted.get::<_, i32>("id");
        for (ship_type, count) in &normalized.ships {
            transaction
                .execute(
                    "INSERT INTO fleet_mission_ships
                        (fleet_id, ship_type, initial_count, current_count)
                     VALUES ($1, $2, $3, $3)",
                    &[&fleet_id, ship_type, count],
                )
                .await
                .map_err(map_fleet_db_error)?;
        }
        append_fleet_event(
            &transaction,
            account.universe_id,
            fleet_id,
            "launch:dispatched",
            "dispatched",
            0,
            Some(account.user_id),
            serde_json::json!({
                "missionType": mission_type.as_str(),
                "targetKind": target_kind.as_str(),
                "target": {
                    "galaxy": normalized.target_galaxy,
                    "system": normalized.target_system,
                    "position": normalized.target_position
                },
                "distance": plan.distance,
                "durationSeconds": plan.travel_time_seconds,
                "holdSeconds": plan.applied_hold_seconds,
                "movementFuelConsumed": plan.movement_fuel_required,
                "holdingFuelConsumed": plan.holding_fuel_required,
                "fuelConsumed": plan.fuel_required,
                "cargoCapacity": plan.cargo_capacity
            }),
        )
        .await?;
        transaction
            .execute(
                "INSERT INTO player_activity_log
                    (user_id, activity_type, activity_data, planet_id)
                 VALUES ($1, 'fleet_dispatch', $2, $3)",
                &[
                    &account.user_id,
                    &Json(&serde_json::json!({
                        "fleetId": fleet_id,
                        "missionType": mission_type.as_str(),
                        "commandId": normalized.command_id
                    })),
                    &source.planet_id,
                ],
            )
            .await
            .map_err(map_fleet_db_error)?;
        // FLT-021: the target learns of an attack at launch, without the ship
        // counts. A spy is only reported when it arrives (ESP-005).
        if is_hostile_mission(mission_type) && mission_type != FleetMissionType::Espionage {
            if let Some(target) = &target {
                notify_player(
                    &transaction,
                    Notice {
                        user_id: target.owner_id,
                        kind: "under_attack",
                        title: "Incoming hostile fleet",
                        message: "A hostile fleet is approaching your position.",
                        priority: 5,
                        subject: NoticeSubject::Fleet(fleet_id),
                        metadata: serde_json::json!({
                            "event": "incoming_attack",
                            "origin": position_json(source.kind.as_str(), &source.coordinates),
                            "target": position_json(target_kind.as_str(), &target.coordinates),
                            "arrivesAt": arrival
                        }),
                    },
                )
                .await?;
            }
        }
        if mission_type == FleetMissionType::AcsJoin {
            let assigned = transaction
                .execute(
                    "UPDATE acs_group_members
                     SET fleet_id = $4
                     WHERE universe_id = $1 AND group_id = $2 AND user_id = $3
                       AND fleet_id IS NULL",
                    &[
                        &account.universe_id,
                        &normalized.acs_group_id,
                        &account.user_id,
                        &fleet_id,
                    ],
                )
                .await
                .map_err(map_fleet_db_error)?;
            if assigned != 1 {
                return Err(FleetWriteError::Invalid(
                    "ACS membership launch slot is no longer available".to_string(),
                ));
            }
        }
        transaction.commit().await.map_err(map_fleet_db_error)?;

        let mission = self
            .fleet_mission_for_user(
                &account.user_id.to_string(),
                account.universe_id,
                &fleet_id.to_string(),
            )
            .await
            .map_err(FleetWriteError::Database)?
            .ok_or(FleetWriteError::NotFound)?;
        Ok(FleetLaunchResult {
            mission,
            idempotent_replay: false,
        })
    }
}

fn normalize_launch_input(
    mut input: FleetLaunchInput,
) -> Result<FleetLaunchInput, FleetWriteError> {
    input.user_id = input.user_id.trim().to_string();
    input.origin_planet_id = input.origin_planet_id.trim().to_string();
    input.origin_moon_id = input
        .origin_moon_id
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty());
    input.command_id = input.command_id.trim().to_string();
    input.mission_type = input.mission_type.trim().to_ascii_lowercase();
    input.target_kind = input.target_kind.trim().to_ascii_lowercase();
    if input.command_id.is_empty() || input.command_id.len() > MAX_COMMAND_ID_BYTES {
        return Err(FleetWriteError::Invalid(
            "command id is outside supported bounds".to_string(),
        ));
    }
    if input.universe_id <= 0 {
        return Err(FleetWriteError::Invalid(
            "universe id must be positive".to_string(),
        ));
    }
    if input.source_kind == FleetSourceKind::Moon && input.origin_moon_id.is_none() {
        return Err(FleetWriteError::Invalid(
            "moon source requires origin moon id".to_string(),
        ));
    }
    if input.source_kind == FleetSourceKind::Planet && input.origin_moon_id.is_some() {
        return Err(FleetWriteError::Invalid(
            "planet source cannot include origin moon id".to_string(),
        ));
    }
    if input.ships.is_empty() {
        return Err(FleetWriteError::Invalid(
            "fleet requires at least one ship type".to_string(),
        ));
    }
    let mut normalized_ships = BTreeMap::new();
    for (ship_type, count) in input.ships {
        let ship_type = ship_type.trim().to_ascii_lowercase();
        if !SHIP_TYPES.contains(&ship_type.as_str()) {
            return Err(FleetWriteError::Invalid(format!(
                "unsupported fleet ship type: {ship_type}"
            )));
        }
        if normalized_ships.insert(ship_type.clone(), count).is_some() {
            return Err(FleetWriteError::Invalid(format!(
                "duplicate fleet ship type: {ship_type}"
            )));
        }
    }
    input.ships = normalized_ships;
    Ok(input)
}

fn launch_request_fingerprint(input: &FleetLaunchInput) -> [u8; 32] {
    let mut hasher = Sha256::new();
    hasher.update(b"universus-fleet-launch-v1\0");
    fingerprint_field(&mut hasher, input.user_id.as_bytes());
    fingerprint_field(&mut hasher, &input.universe_id.to_be_bytes());
    fingerprint_field(&mut hasher, input.command_id.as_bytes());
    fingerprint_field(&mut hasher, input.mission_type.as_bytes());
    fingerprint_field(&mut hasher, input.source_kind.as_str().as_bytes());
    fingerprint_field(&mut hasher, input.origin_planet_id.as_bytes());
    fingerprint_optional_field(&mut hasher, input.origin_moon_id.as_deref());
    fingerprint_field(&mut hasher, input.target_kind.as_bytes());
    fingerprint_field(&mut hasher, &input.target_galaxy.to_be_bytes());
    fingerprint_field(&mut hasher, &input.target_system.to_be_bytes());
    fingerprint_field(&mut hasher, &input.target_position.to_be_bytes());
    match input.acs_group_id {
        Some(value) => {
            hasher.update([1]);
            fingerprint_field(&mut hasher, &value.to_be_bytes());
        }
        None => hasher.update([0]),
    }
    fingerprint_field(&mut hasher, &input.cargo_metal.to_be_bytes());
    fingerprint_field(&mut hasher, &input.cargo_crystal.to_be_bytes());
    fingerprint_field(&mut hasher, &input.cargo_deuterium.to_be_bytes());
    fingerprint_field(&mut hasher, &input.speed_percent.to_be_bytes());
    fingerprint_field(&mut hasher, &input.hold_seconds.to_be_bytes());
    for (ship_type, count) in &input.ships {
        fingerprint_field(&mut hasher, ship_type.as_bytes());
        fingerprint_field(&mut hasher, &count.to_be_bytes());
    }
    hasher.finalize().into()
}

fn fingerprint_optional_field(hasher: &mut Sha256, value: Option<&str>) {
    match value {
        Some(value) => {
            hasher.update([1]);
            fingerprint_field(hasher, value.as_bytes());
        }
        None => hasher.update([0]),
    }
}

async fn lock_launch_account(
    transaction: &Transaction<'_>,
    input: &FleetLaunchInput,
) -> Result<AccountState, FleetWriteError> {
    let user_id = parse_i32(&input.user_id)?;
    let row = transaction
        .query_opt(
            "SELECT users.id, users.universe_id, users.alliance_id,
                    COALESCE(scores.total_score, 0)::BIGINT AS score,
                    COALESCE(research.computer_technology, 0) AS computer_technology,
                    COALESCE(research.astrophysics, 0) AS astrophysics,
                    users.is_banned,
                    users.vacation_mode,
                    users.privacy_restriction_active,
                    users.privacy_erasure_pending,
                    COALESCE(users.account_status, 'active') AS account_status,
                    COALESCE(users.is_locked, FALSE) AS is_locked,
                    EXISTS (
                        SELECT 1 FROM account_suspensions AS suspension
                        WHERE suspension.user_id = users.id
                          AND suspension.is_active
                          AND suspension.lifted_at IS NULL
                          AND (suspension.expires_at IS NULL OR suspension.expires_at > now())
                    ) AS suspended
             FROM users
             LEFT JOIN player_scores AS scores ON scores.user_id = users.id
             LEFT JOIN research ON research.user_id = users.id
             WHERE users.id = $1 AND users.universe_id = $2
             FOR UPDATE OF users",
            &[&user_id, &input.universe_id],
        )
        .await
        .map_err(map_fleet_db_error)?
        .ok_or(FleetWriteError::NotFound)?;
    if row.get::<_, bool>("vacation_mode") {
        return Err(FleetWriteError::VacationMode);
    }
    if row.get::<_, bool>("is_banned")
        || row.get::<_, bool>("privacy_restriction_active")
        || row.get::<_, bool>("privacy_erasure_pending")
        || row.get::<_, bool>("is_locked")
        || row.get::<_, bool>("suspended")
        || row.get::<_, String>("account_status") != "active"
    {
        return Err(FleetWriteError::Restricted);
    }
    Ok(AccountState {
        user_id,
        universe_id: row.get("universe_id"),
        alliance_id: row.get("alliance_id"),
        score: row.get("score"),
        computer_technology: row.get("computer_technology"),
        astrophysics: row.get("astrophysics"),
    })
}

async fn find_idempotent_mission(
    transaction: &Transaction<'_>,
    universe_id: i64,
    user_id: i32,
    command_id: &str,
    fingerprint: &[u8; 32],
) -> Result<Option<i32>, FleetWriteError> {
    let row = transaction
        .query_opt(
            "SELECT id, request_fingerprint
             FROM fleets
             WHERE universe_id = $1 AND user_id = $2 AND command_id = $3",
            &[&universe_id, &user_id, &command_id],
        )
        .await
        .map_err(map_fleet_db_error)?;
    let Some(row) = row else {
        return Ok(None);
    };
    if row.get::<_, Vec<u8>>("request_fingerprint").as_slice() != fingerprint {
        return Err(FleetWriteError::IdempotencyConflict);
    }
    Ok(Some(row.get("id")))
}

async fn lock_source_location(
    transaction: &Transaction<'_>,
    input: &FleetLaunchInput,
    account: &AccountState,
) -> Result<LocationState, FleetWriteError> {
    let planet_id = parse_i32(&input.origin_planet_id)?;
    match input.source_kind {
        FleetSourceKind::Planet => {
            let row = transaction
                .query_opt(
                    &format!(
                        "SELECT p.id AS planet_id, NULL::INTEGER AS moon_id, p.user_id,
                                p.universe_id, u.alliance_id, p.galaxy, p.system, p.position,
                                COALESCE(p.metal, 0)::BIGINT AS metal,
                                COALESCE(p.crystal, 0)::BIGINT AS crystal,
                                COALESCE(p.deuterium, 0)::BIGINT AS deuterium,
                                NULL::INTEGER AS moon_diameter,
                                COALESCE(score.total_score, 0)::BIGINT AS owner_score,
                                FALSE AS owner_restricted, FALSE AS owner_vacation,
                                {}, {}
                         FROM planets AS p
                         JOIN users AS u ON u.id = p.user_id AND u.universe_id = p.universe_id
                         LEFT JOIN player_scores AS score ON score.user_id = u.id
                         WHERE p.id = $1 AND p.user_id = $2 AND p.universe_id = $3
                         FOR UPDATE OF p",
                        location_ship_select("p"),
                        location_defense_select("p")
                    ),
                    &[&planet_id, &account.user_id, &account.universe_id],
                )
                .await
                .map_err(map_fleet_db_error)?
                .ok_or(FleetWriteError::NotFound)?;
            Ok(map_location_row(FleetSourceKind::Planet, &row))
        }
        FleetSourceKind::Moon => {
            let moon_id = parse_i32(input.origin_moon_id.as_deref().unwrap_or_default())?;
            let row = transaction
                .query_opt(
                    &format!(
                        "SELECT p.id AS planet_id, m.id AS moon_id, m.user_id,
                                m.universe_id, u.alliance_id, p.galaxy, p.system, p.position,
                                m.metal, m.crystal, m.deuterium, m.diameter AS moon_diameter,
                                COALESCE(score.total_score, 0)::BIGINT AS owner_score,
                                FALSE AS owner_restricted, FALSE AS owner_vacation,
                                {}, {}
                         FROM moons AS m
                         JOIN planets AS p
                           ON p.universe_id = m.universe_id AND p.id = m.planet_id
                         JOIN users AS u ON u.id = m.user_id AND u.universe_id = m.universe_id
                         LEFT JOIN player_scores AS score ON score.user_id = u.id
                         WHERE m.id = $1 AND m.planet_id = $2
                           AND m.user_id = $3 AND m.universe_id = $4
                           AND m.destroyed_at IS NULL
                         FOR UPDATE OF m",
                        location_ship_select("m"),
                        location_defense_select("m")
                    ),
                    &[&moon_id, &planet_id, &account.user_id, &account.universe_id],
                )
                .await
                .map_err(map_fleet_db_error)?
                .ok_or(FleetWriteError::NotFound)?;
            Ok(map_location_row(FleetSourceKind::Moon, &row))
        }
    }
}

async fn lock_and_validate_target(
    transaction: &Transaction<'_>,
    input: &FleetLaunchInput,
    account: &AccountState,
    mission_type: FleetMissionType,
    target_kind: FleetTargetKind,
    config: &FleetServerConfig,
) -> Result<Option<LocationState>, FleetWriteError> {
    if matches!(
        mission_type,
        FleetMissionType::AcsAttack | FleetMissionType::AcsDefend | FleetMissionType::AcsJoin
    ) {
        validate_acs_launch(transaction, input, account, mission_type, target_kind).await?;
    } else if input.acs_group_id.is_some() {
        return Err(FleetWriteError::Invalid(
            "ACS group is only valid for ACS missions".to_string(),
        ));
    }
    let coordinates = Coordinates::new(
        input.target_galaxy,
        input.target_system,
        input.target_position,
    );
    let location = match target_kind {
        FleetTargetKind::Planet => {
            Some(lock_target_planet(transaction, account.universe_id, &coordinates).await?)
        }
        FleetTargetKind::Moon => {
            Some(lock_target_moon(transaction, account.universe_id, &coordinates).await?)
        }
        FleetTargetKind::Debris => {
            let exists = transaction
                .query_opt(
                    "SELECT id FROM debris_fields
                     WHERE universe_id = $1 AND galaxy = $2 AND system = $3 AND position = $4
                     FOR UPDATE",
                    &[
                        &account.universe_id,
                        &coordinates.galaxy,
                        &coordinates.system,
                        &coordinates.position,
                    ],
                )
                .await
                .map_err(map_fleet_db_error)?;
            if exists.is_none() {
                return Err(FleetWriteError::NotFound);
            }
            None
        }
        FleetTargetKind::EmptyCoordinate => {
            let occupied = transaction
                .query_opt(
                    "SELECT id FROM planets
                     WHERE universe_id = $1 AND galaxy = $2 AND system = $3 AND position = $4
                     FOR SHARE",
                    &[
                        &account.universe_id,
                        &coordinates.galaxy,
                        &coordinates.system,
                        &coordinates.position,
                    ],
                )
                .await
                .map_err(map_fleet_db_error)?;
            if occupied.is_some() {
                return Err(FleetWriteError::Invalid(
                    "colonization target is occupied".to_string(),
                ));
            }
            let planet_count = transaction
                .query_one(
                    "SELECT COUNT(*)::BIGINT AS count FROM planets
                     WHERE universe_id = $1 AND user_id = $2",
                    &[&account.universe_id, &account.user_id],
                )
                .await
                .map_err(map_fleet_db_error)?
                .get::<_, i64>("count");
            let maximum_planets = 1_i64 + i64::from((account.astrophysics + 1) / 2);
            if planet_count >= maximum_planets {
                return Err(FleetWriteError::Invalid(
                    "astrophysics level does not allow another colony".to_string(),
                ));
            }
            None
        }
        FleetTargetKind::ExpeditionSlot => None,
    };

    if let Some(target) = &location {
        if target.owner_restricted || target.owner_vacation {
            return Err(FleetWriteError::TargetProtected);
        }
        if is_hostile_mission(mission_type) {
            if target.owner_id == account.user_id
                || (account.alliance_id.is_some() && account.alliance_id == target.alliance_id)
            {
                return Err(FleetWriteError::Invalid(
                    "hostile mission cannot target self or an ally".to_string(),
                ));
            }
            if is_score_protected(account.score, target.owner_score, config) {
                return Err(FleetWriteError::TargetProtected);
            }
        }
        if matches!(mission_type, FleetMissionType::Deploy) && target.owner_id != account.user_id {
            return Err(FleetWriteError::Invalid(
                "deploy missions require a self-owned destination".to_string(),
            ));
        }
        if matches!(mission_type, FleetMissionType::AcsDefend)
            && target.owner_id != account.user_id
            && (account.alliance_id.is_none() || account.alliance_id != target.alliance_id)
        {
            return Err(FleetWriteError::Invalid(
                "ACS defend destination must belong to self or an ally".to_string(),
            ));
        }
    }
    Ok(location)
}

async fn validate_acs_launch(
    transaction: &Transaction<'_>,
    input: &FleetLaunchInput,
    account: &AccountState,
    mission_type: FleetMissionType,
    target_kind: FleetTargetKind,
) -> Result<(), FleetWriteError> {
    let group_id = input
        .acs_group_id
        .ok_or_else(|| FleetWriteError::Invalid("ACS mission requires an ACS group".to_string()))?;
    let row = transaction
        .query_opt(
            "SELECT acs.mission_type, acs.target_kind, acs.target_galaxy,
                    acs.target_system, acs.target_position, acs.status,
                    acs.departure_window_start <= now()
                        AND acs.departure_window_end >= now() AS window_open,
                    member.user_id IS NOT NULL AS is_member,
                    member.fleet_id IS NULL AS launch_slot_available
             FROM acs_groups AS acs
             LEFT JOIN acs_group_members AS member
               ON member.universe_id = acs.universe_id
              AND member.group_id = acs.id AND member.user_id = $3
             WHERE acs.universe_id = $1 AND acs.id = $2
             FOR UPDATE OF acs",
            &[&account.universe_id, &group_id, &account.user_id],
        )
        .await
        .map_err(map_fleet_db_error)?
        .ok_or(FleetWriteError::NotFound)?;
    let expected_type = if mission_type == FleetMissionType::AcsDefend {
        "defend"
    } else {
        "attack"
    };
    if row.get::<_, String>("mission_type") != expected_type
        || row.get::<_, String>("target_kind") != target_kind.as_str()
        || row.get::<_, i32>("target_galaxy") != input.target_galaxy
        || row.get::<_, i32>("target_system") != input.target_system
        || row.get::<_, i32>("target_position") != input.target_position
        || row.get::<_, String>("status") != "forming"
        || !row.get::<_, bool>("window_open")
        || !row.get::<_, bool>("is_member")
        || (mission_type == FleetMissionType::AcsJoin
            && !row.get::<_, bool>("launch_slot_available"))
    {
        return Err(FleetWriteError::Invalid(
            "ACS group does not authorize this launch".to_string(),
        ));
    }
    Ok(())
}

async fn reconcile_acs_rendezvous(
    transaction: &Transaction<'_>,
    input: &FleetLaunchInput,
    account: &AccountState,
    mission_type: FleetMissionType,
    candidate_arrival: i64,
) -> Result<(i64, i32), FleetWriteError> {
    if !matches!(
        mission_type,
        FleetMissionType::AcsAttack | FleetMissionType::AcsJoin
    ) {
        return Ok((candidate_arrival, 0));
    }
    let group_id = input
        .acs_group_id
        .ok_or_else(|| FleetWriteError::Invalid("ACS attack requires an ACS group".to_string()))?;
    let schedule = transaction
        .query_opt(
            "UPDATE acs_groups
             SET schedule_generation = schedule_generation +
                    CASE WHEN rendezvous_at IS NULL
                                   OR rendezvous_at <
                                      to_timestamp(($3::BIGINT)::DOUBLE PRECISION)
                         THEN 1 ELSE 0 END,
                 rendezvous_at = GREATEST(
                    COALESCE(rendezvous_at,
                             to_timestamp(($3::BIGINT)::DOUBLE PRECISION)),
                    to_timestamp(($3::BIGINT)::DOUBLE PRECISION))
             WHERE universe_id = $1 AND id = $2 AND mission_type = 'attack'
               AND status = 'forming'
               AND departure_window_start <= clock_timestamp()
               AND departure_window_end >= clock_timestamp()
             RETURNING EXTRACT(EPOCH FROM rendezvous_at)::BIGINT AS rendezvous_unix,
                       schedule_generation",
            &[&account.universe_id, &group_id, &candidate_arrival],
        )
        .await
        .map_err(map_fleet_db_error)?
        .ok_or_else(|| {
            FleetWriteError::Invalid("ACS group launch window is no longer open".to_string())
        })?;
    let rendezvous = schedule.get::<_, i64>("rendezvous_unix");
    let generation = schedule.get::<_, i32>("schedule_generation");

    // A later, slower participant moves every still-forming attack forward in
    // the same transaction. The migration trigger permits only this monotonic
    // update to the locked group's exact rendezvous timestamp/generation.
    transaction
        .execute(
            "UPDATE fleets
             SET arrives_at = to_timestamp(($3::BIGINT)::DOUBLE PRECISION),
                 arrival_time = to_timestamp(($3::BIGINT)::DOUBLE PRECISION)
                                AT TIME ZONE 'UTC',
                 returns_at = to_timestamp(($3::BIGINT)::DOUBLE PRECISION) +
                              make_interval(secs => duration_seconds::DOUBLE PRECISION),
                 return_time = (to_timestamp(($3::BIGINT)::DOUBLE PRECISION) +
                                make_interval(secs => duration_seconds::DOUBLE PRECISION))
                               AT TIME ZONE 'UTC',
                 phase_due_at = to_timestamp(($3::BIGINT)::DOUBLE PRECISION),
                 acs_schedule_generation = $4
             WHERE universe_id = $1 AND acs_group_id = $2
               AND mission_type IN ('acs_attack', 'acs_join')
               AND status = 'outbound' AND arrival_resolved_at IS NULL
               AND recalled_at IS NULL
               AND arrives_at < to_timestamp(($3::BIGINT)::DOUBLE PRECISION)",
            &[&account.universe_id, &group_id, &rendezvous, &generation],
        )
        .await
        .map_err(map_fleet_db_error)?;
    Ok((rendezvous, generation))
}

pub(crate) async fn lock_target_planet(
    transaction: &Transaction<'_>,
    universe_id: i64,
    coordinates: &Coordinates,
) -> Result<LocationState, FleetWriteError> {
    let row = transaction
        .query_opt(
            &format!(
                "SELECT p.id AS planet_id, NULL::INTEGER AS moon_id, p.user_id,
                        p.universe_id, u.alliance_id, p.galaxy, p.system, p.position,
                        COALESCE(p.metal, 0)::BIGINT AS metal,
                        COALESCE(p.crystal, 0)::BIGINT AS crystal,
                        COALESCE(p.deuterium, 0)::BIGINT AS deuterium,
                        NULL::INTEGER AS moon_diameter,
                        COALESCE(score.total_score, 0)::BIGINT AS owner_score,
                        (u.is_banned OR u.privacy_restriction_active
                         OR u.privacy_erasure_pending OR COALESCE(u.is_locked, FALSE)
                         OR COALESCE(u.account_status, 'active') <> 'active') AS owner_restricted,
                        u.vacation_mode AS owner_vacation,
                        {}, {}
                 FROM planets AS p
                 JOIN users AS u ON u.id = p.user_id AND u.universe_id = p.universe_id
                 LEFT JOIN player_scores AS score ON score.user_id = u.id
                 WHERE p.universe_id = $1 AND p.galaxy = $2
                   AND p.system = $3 AND p.position = $4
                 FOR UPDATE OF p, u",
                location_ship_select("p"),
                location_defense_select("p")
            ),
            &[
                &universe_id,
                &coordinates.galaxy,
                &coordinates.system,
                &coordinates.position,
            ],
        )
        .await
        .map_err(map_fleet_db_error)?
        .ok_or(FleetWriteError::NotFound)?;
    Ok(map_location_row(FleetSourceKind::Planet, &row))
}

pub(crate) async fn lock_target_moon(
    transaction: &Transaction<'_>,
    universe_id: i64,
    coordinates: &Coordinates,
) -> Result<LocationState, FleetWriteError> {
    let row = transaction
        .query_opt(
            &format!(
                "SELECT p.id AS planet_id, m.id AS moon_id, m.user_id,
                        m.universe_id, u.alliance_id, p.galaxy, p.system, p.position,
                        m.metal, m.crystal, m.deuterium, m.diameter AS moon_diameter,
                        COALESCE(score.total_score, 0)::BIGINT AS owner_score,
                        (u.is_banned OR u.privacy_restriction_active
                         OR u.privacy_erasure_pending OR COALESCE(u.is_locked, FALSE)
                         OR COALESCE(u.account_status, 'active') <> 'active') AS owner_restricted,
                        u.vacation_mode AS owner_vacation,
                        {}, {}
                 FROM moons AS m
                 JOIN planets AS p
                   ON p.universe_id = m.universe_id AND p.id = m.planet_id
                 JOIN users AS u ON u.id = m.user_id AND u.universe_id = m.universe_id
                 LEFT JOIN player_scores AS score ON score.user_id = u.id
                 WHERE m.universe_id = $1 AND p.galaxy = $2
                   AND p.system = $3 AND p.position = $4
                   AND m.destroyed_at IS NULL
                 FOR UPDATE OF m, u",
                location_ship_select("m"),
                location_defense_select("m")
            ),
            &[
                &universe_id,
                &coordinates.galaxy,
                &coordinates.system,
                &coordinates.position,
            ],
        )
        .await
        .map_err(map_fleet_db_error)?
        .ok_or(FleetWriteError::NotFound)?;
    Ok(map_location_row(FleetSourceKind::Moon, &row))
}

fn is_hostile_mission(mission_type: FleetMissionType) -> bool {
    matches!(
        mission_type,
        FleetMissionType::Attack
            | FleetMissionType::Espionage
            | FleetMissionType::Destroy
            | FleetMissionType::AcsAttack
            | FleetMissionType::AcsJoin
    )
}

fn is_score_protected(
    attacker_score: i64,
    defender_score: i64,
    config: &FleetServerConfig,
) -> bool {
    if !config.noob_protection_enabled {
        return false;
    }
    let multiplier = i128::from(config.noob_protection_multiplier_milli);
    let attacker = i128::from(attacker_score.max(0)) * 1_000;
    let defender = i128::from(defender_score.max(0)) * 1_000;
    (defender_score < config.noob_protection_points
        && attacker > multiplier * i128::from(defender_score.max(0)))
        || (attacker_score < config.noob_protection_points
            && defender > multiplier * i128::from(attacker_score.max(0)))
}

async fn ensure_fleet_slots(
    transaction: &Transaction<'_>,
    account: &AccountState,
    source: &LocationState,
    config: &FleetServerConfig,
) -> Result<(), FleetWriteError> {
    let counts = transaction
        .query_one(
            "SELECT COUNT(*) FILTER (
                        WHERE status IN ('outbound', 'returning')
                    )::BIGINT AS user_active,
                    COUNT(*) FILTER (
                        WHERE status IN ('outbound', 'returning')
                          AND origin_kind = $3
                          AND origin_planet_id = $4
                          AND origin_moon_id IS NOT DISTINCT FROM $5
                    )::BIGINT AS location_active
             FROM fleets
             WHERE universe_id = $1 AND user_id = $2",
            &[
                &account.universe_id,
                &account.user_id,
                &source.kind.as_str(),
                &source.planet_id,
                &source.moon_id,
            ],
        )
        .await
        .map_err(map_fleet_db_error)?;
    let user_limit = 1_i64 + i64::from(account.computer_technology.max(0));
    if counts.get::<_, i64>("user_active") >= user_limit
        || counts.get::<_, i64>("location_active") >= config.max_active_per_location
    {
        return Err(FleetWriteError::FleetSlotsExhausted);
    }
    Ok(())
}

fn ensure_source_inventory(
    source: &LocationState,
    requested: &BTreeMap<String, i64>,
) -> Result<(), FleetWriteError> {
    if requested.iter().any(|(ship_type, requested)| {
        *requested <= 0 || source.ships.get(ship_type).copied().unwrap_or(0) < *requested
    }) {
        Err(FleetWriteError::InsufficientShips)
    } else {
        Ok(())
    }
}

fn ensure_source_resources(
    source: &LocationState,
    cargo: &Resources,
    fuel: i64,
) -> Result<(), FleetWriteError> {
    let total_deuterium = cargo
        .deuterium
        .checked_add(fuel)
        .ok_or_else(|| FleetWriteError::Invalid("deuterium deduction overflow".to_string()))?;
    if source.metal < cargo.metal
        || source.crystal < cargo.crystal
        || source.deuterium < total_deuterium
    {
        Err(FleetWriteError::InsufficientResources)
    } else {
        Ok(())
    }
}

async fn deduct_launch_inventory(
    transaction: &Transaction<'_>,
    source: &LocationState,
    ships: &BTreeMap<String, i64>,
    cargo: &Resources,
    fuel: i64,
) -> Result<(), FleetWriteError> {
    let (table, location_id) = location_table_and_id(source)?;
    let deuterium = cargo
        .deuterium
        .checked_add(fuel)
        .ok_or_else(|| FleetWriteError::Invalid("deuterium deduction overflow".to_string()))?;
    let resource_update = transaction
        .execute(
            &format!(
                "UPDATE {table}
                 SET metal = metal - $2, crystal = crystal - $3, deuterium = deuterium - $4
                 WHERE id = $1 AND metal >= $2 AND crystal >= $3 AND deuterium >= $4"
            ),
            &[&location_id, &cargo.metal, &cargo.crystal, &deuterium],
        )
        .await
        .map_err(map_fleet_db_error)?;
    if resource_update != 1 {
        return Err(FleetWriteError::InsufficientResources);
    }
    for (ship_type, count) in ships {
        if !SHIP_TYPES.contains(&ship_type.as_str()) {
            return Err(FleetWriteError::Invalid(
                "unsupported ship type".to_string(),
            ));
        }
        let updated = transaction
            .execute(
                &format!(
                    "UPDATE {table}
                     SET {ship_type} = {ship_type} - $2
                     WHERE id = $1 AND {ship_type} >= $2"
                ),
                &[&location_id, count],
            )
            .await
            .map_err(map_fleet_db_error)?;
        if updated != 1 {
            return Err(FleetWriteError::InsufficientShips);
        }
    }
    Ok(())
}

fn map_fleet_insert_error(error: tokio_postgres::Error) -> FleetWriteError {
    if error.code() == Some(&SqlState::UNIQUE_VIOLATION) {
        FleetWriteError::IdempotencyConflict
    } else {
        map_fleet_db_error(error)
    }
}
