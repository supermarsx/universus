//! Fleet launch: validation, locking, deduction and idempotency.

use std::collections::{BTreeMap, HashMap};

use game_fleet::movement::{plan_mission, DriveLevels, MissionRequest};
use game_fleet::{
    AuthoritativeMissionPlan, Coordinates, FleetComposition, FleetMissionType, FleetTargetKind,
    Resources,
};
use rand::rngs::OsRng;
use rand::RngCore;
use sha2::{Digest, Sha256};
use tokio_postgres::error::SqlState;
use tokio_postgres::types::Json;

use super::acs::{
    add_member, check_holding_places, ensure_verified, join_schedule, lock_group_to_join,
    validate_join,
};
use super::arrival::change_ships;
use super::config::{load_fleet_server_config, FleetServerConfig};
use super::moon_hooks::ensure_destroy_pause;
use super::notices::{append_fleet_event, notify_player, Notice, NoticeSubject};
use super::types::{
    fingerprint_field, location_defense_select, location_ship_select, location_table_and_id,
    map_fleet_db_error, map_location_row, parse_i32, position_json, FleetLaunchInput,
    FleetLaunchResult, FleetPreview, FleetSourceKind, FleetWriteError, LocationState, SHIP_TYPES,
};
use crate::bots::ensure_bot_limits;
use crate::cached::{Cached, Transaction};
use crate::{alliance_attack_rule, premium_bonuses, AllianceError, AttackRule, Database};

const MAX_COMMAND_ID_BYTES: usize = 128;
const ESPIONAGE_BURST_SECONDS: i64 = 60;
const ESPIONAGE_TARGET_SECONDS: i64 = 24 * 60 * 60;

#[derive(Debug, Clone)]
pub(crate) struct AccountState {
    pub(crate) user_id: i32,
    pub(crate) universe_id: i64,
    pub(crate) score: i64,
    pub(crate) computer_technology: i32,
    pub(crate) astrophysics: i32,
    pub(crate) drives: DriveLevels,
}

/// A launch that has passed every check. Nothing has been taken yet.
struct PreparedLaunch {
    black_hole_percent: u8,
    bashing: Option<serde_json::Value>,
    mission_type: FleetMissionType,
    target_kind: FleetTargetKind,
    source: LocationState,
    target: Option<LocationState>,
    cargo: Resources,
    plan: AuthoritativeMissionPlan,
}

impl Database {
    /// What a launch would do now, or why it would be refused (FLT-024). The
    /// command id is not used, and nothing is changed.
    pub async fn preview_fleet(
        &self,
        mut input: FleetLaunchInput,
    ) -> Result<FleetPreview, FleetWriteError> {
        input.command_id = "preview".to_string();
        let normalized = normalize_launch_input(input)?;
        self.accrue_launch_site(&normalized).await?;
        let mut client = self
            .pool
            .get()
            .await
            .map_err(|error| FleetWriteError::Database(error.to_string()))?;
        let transaction = client.transaction().await.map_err(map_fleet_db_error)?;
        lock_group_to_join(&transaction, &normalized).await?;
        let (account, target_owner) = lock_launch_players(&transaction, &normalized).await?;
        let launch = prepare_launch(&transaction, &normalized, &account, target_owner).await?;
        let result = preview_schedule(&transaction, &normalized, &launch).await?;
        transaction.rollback().await.map_err(map_fleet_db_error)?;
        Ok(result)
    }

    /// Hypothetical, empty expedition. Use the same ownership, movement and
    /// play calendar checks as a preview, but never accrue resources, reserve
    /// ships or require a free slot to compare different compositions.
    pub async fn calculate_expedition(
        &self,
        mut input: FleetLaunchInput,
    ) -> Result<(FleetPreview, serde_json::Value), FleetWriteError> {
        input.command_id = "calculator".to_string();
        input.mission_type = "expedition".to_string();
        input.target_kind = "expedition_slot".to_string();
        input.acs_group_id = None;
        input.cargo_metal = 0;
        input.cargo_crystal = 0;
        input.cargo_deuterium = 0;
        let mut input = normalize_launch_input(input)?;
        let mut client = self
            .pool
            .get()
            .await
            .map_err(|error| FleetWriteError::Database(error.to_string()))?;
        let transaction = client.transaction().await.map_err(map_fleet_db_error)?;
        let account = lock_launch_account(&transaction, &input).await?;
        let config = load_fleet_server_config(&transaction, account.universe_id).await?;
        input.target_position = config.rules.max_positions + 1;
        let source = lock_source_location(&transaction, &input, &account).await?;
        let mission_type = FleetMissionType::Expedition;
        let target_kind = FleetTargetKind::ExpeditionSlot;
        let (plan, cargo) = plan_flight(
            &transaction,
            &input,
            &account,
            &config,
            &source.coordinates,
            mission_type,
            target_kind,
        )
        .await?;
        let launch = PreparedLaunch {
            black_hole_percent: config.rules.expedition_weights.black_hole,
            bashing: None,
            mission_type,
            target_kind,
            source,
            target: None,
            cargo,
            plan,
        };
        let preview = preview_schedule(&transaction, &input, &launch).await?;
        let (slots, active, discoverer) = expedition_slots(&transaction, &account).await?;
        transaction.rollback().await.map_err(map_fleet_db_error)?;
        let mut estimates = super::expedition::estimates(
            &config.rules,
            &input.ships,
            preview.cargo_capacity,
            preview.hold_seconds,
            discoverer,
        );
        estimates["expeditionSlots"] = slots.into();
        estimates["activeExpeditions"] = active.into();
        estimates["targetPosition"] = input.target_position.into();
        Ok((preview, estimates))
    }

    /// Bring the balance of the starting planet up to date. The transaction
    /// then locks and rechecks the exact result.
    async fn accrue_launch_site(&self, input: &FleetLaunchInput) -> Result<(), FleetWriteError> {
        if input.source_kind == FleetSourceKind::Planet {
            self.gameplay_planet_for_user(&input.user_id, &input.origin_planet_id)
                .await
                .map_err(FleetWriteError::Database)?
                .ok_or(FleetWriteError::NotFound)?;
        }
        Ok(())
    }

    pub async fn launch_fleet(
        &self,
        input: FleetLaunchInput,
    ) -> Result<FleetLaunchResult, FleetWriteError> {
        self.launch_with_sitter(input, None).await
    }

    pub(crate) async fn launch_with_sitter(
        &self,
        input: FleetLaunchInput,
        sitter: Option<(i64, i32)>,
    ) -> Result<FleetLaunchResult, FleetWriteError> {
        let normalized = normalize_launch_input(input)?;
        self.accrue_launch_site(&normalized).await?;
        let fingerprint = launch_request_fingerprint(&normalized);
        let mut client = self
            .pool
            .get()
            .await
            .map_err(|error| FleetWriteError::Database(error.to_string()))?;
        let transaction = client.transaction().await.map_err(map_fleet_db_error)?;
        lock_group_to_join(&transaction, &normalized).await?;
        let (account, target_owner) = lock_launch_players(&transaction, &normalized).await?;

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
            drop(client);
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

        let PreparedLaunch {
            black_hole_percent: _,
            bashing,
            mission_type,
            target_kind,
            source,
            target,
            cargo,
            plan,
        } = prepare_launch(&transaction, &normalized, &account, target_owner).await?;

        if let Some((grant, actor)) = sitter {
            if mission_type != FleetMissionType::Deploy
                || !crate::sitting::authorize(&transaction, grant, actor, account.user_id, true)
                    .await
                    .map_err(map_fleet_db_error)?
            {
                return Err(FleetWriteError::Restricted);
            }
        }
        deduct_launch_inventory(
            &transaction,
            &source,
            &normalized.ships,
            &cargo,
            plan.fuel_required,
        )
        .await?;

        let departure = launch_time(&transaction).await?;
        let unadjusted_arrival = departure
            .checked_add(plan.travel_time_seconds)
            .ok_or_else(|| FleetWriteError::Invalid("fleet arrival overflow".to_string()))?;
        let schedule =
            join_schedule(&transaction, &normalized, departure, unadjusted_arrival).await?;
        let arrival = schedule.arrival;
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
        let (fleet_id, arrival) = store_fleet(
            &transaction,
            &NewFleet {
                bashing,
                user_id: account.user_id,
                universe_id: account.universe_id,
                command_id: &normalized.command_id,
                fingerprint: &fingerprint,
                mission_type,
                source: &source,
                target_kind,
                target: target.as_ref(),
                target_coordinates: Coordinates::new(
                    normalized.target_galaxy,
                    normalized.target_system,
                    normalized.target_position,
                ),
                acs_group_id: normalized.acs_group_id,
                acs_schedule_generation: schedule.generation,
                ships: &normalized.ships,
                cargo: &cargo,
                plan: &plan,
                departure,
                unadjusted_arrival,
                arrival,
                return_at,
            },
        )
        .await?;
        // FLT-021: the target learns of an attack at launch, without the ship
        // counts. A spy is only reported when it arrives (ESP-005).
        if is_hostile_mission(mission_type) && mission_type != FleetMissionType::Espionage {
            if let Some(target) = &target {
                notify_player(
                    &transaction,
                    Notice {
                        user_id: target.owner_id,
                        kind: "under_attack",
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
            add_member(&transaction, &normalized, &account, fleet_id).await?;
        }
        transaction.commit().await.map_err(map_fleet_db_error)?;
        // Reading the mission takes a connection of its own. Many launches that
        // each hold one and wait for another would wait for ever.
        drop(client);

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

/// A fleet that has passed every check and whose ships, cargo and fuel have been
/// taken from their stocks.
pub(crate) struct NewFleet<'a> {
    pub(crate) bashing: Option<serde_json::Value>,
    pub(crate) user_id: i32,
    pub(crate) universe_id: i64,
    pub(crate) command_id: &'a str,
    pub(crate) fingerprint: &'a [u8; 32],
    pub(crate) mission_type: FleetMissionType,
    pub(crate) source: &'a LocationState,
    pub(crate) target_kind: FleetTargetKind,
    pub(crate) target: Option<&'a LocationState>,
    pub(crate) target_coordinates: Coordinates,
    pub(crate) acs_group_id: Option<i32>,
    pub(crate) acs_schedule_generation: i32,
    pub(crate) ships: &'a BTreeMap<String, i64>,
    pub(crate) cargo: &'a Resources,
    pub(crate) plan: &'a AuthoritativeMissionPlan,
    /// Unix times.
    pub(crate) departure: i64,
    pub(crate) unadjusted_arrival: i64,
    pub(crate) arrival: i64,
    pub(crate) return_at: i64,
}

/// Write the fleet, its ships, its first event and the activity entry.
pub(crate) async fn store_fleet(
    transaction: &Transaction<'_>,
    fleet: &NewFleet<'_>,
) -> Result<(i32, i64), FleetWriteError> {
    let mut resolution_seed = [0_u8; 32];
    OsRng.fill_bytes(&mut resolution_seed);
    let ships_json = serde_json::to_value(fleet.ships)
        .map_err(|error| FleetWriteError::Invalid(error.to_string()))?;
    let target_planet_id = fleet.target.map(|location| location.planet_id);
    let target_moon_id = fleet.target.and_then(|location| location.moon_id);
    let target_owner_id = fleet.target.map(|location| location.owner_id);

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
                 acs_schedule_generation, target_owner_id, status, result)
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
                 $36, $37, $38, $39, $40, $41, $42, $43, $44,
                 'outbound', '{}'::jsonb)
             RETURNING id, unix_seconds(arrives_at) AS actual_arrival",
            &[
                &fleet.user_id,
                &fleet.universe_id,
                &fleet.command_id,
                &&fleet.fingerprint[..],
                &&resolution_seed[..],
                &fleet.mission_type.as_str(),
                &fleet.source.kind.as_str(),
                &fleet.source.planet_id,
                &fleet.source.moon_id,
                &fleet.source.coordinates.galaxy,
                &fleet.source.coordinates.system,
                &fleet.source.coordinates.position,
                &fleet.target_kind.as_str(),
                &target_planet_id,
                &target_moon_id,
                &fleet.target_coordinates.galaxy,
                &fleet.target_coordinates.system,
                &fleet.target_coordinates.position,
                &fleet.acs_group_id,
                &fleet.departure,
                &fleet.unadjusted_arrival,
                &fleet.arrival,
                &fleet.return_at,
                &fleet.plan.distance,
                &fleet.plan.fleet_speed,
                &fleet.plan.travel_time_seconds,
                &fleet.plan.applied_hold_seconds,
                &fleet.plan.movement_fuel_required,
                &fleet.plan.holding_fuel_required,
                &fleet.plan.fuel_required,
                &fleet.plan.cargo_capacity,
                &Json(&ships_json),
                &fleet.cargo.metal,
                &fleet.cargo.crystal,
                &fleet.cargo.deuterium,
                &fleet.plan.applied_universe_speed,
                &fleet.plan.applied_speed_percent,
                &fleet.plan.applied_fuel_multiplier_milli,
                &fleet.plan.applied_cargo_multiplier_milli,
                &fleet.plan.applied_max_galaxies,
                &fleet.plan.applied_max_systems,
                &fleet.plan.applied_max_positions,
                &fleet.acs_schedule_generation,
                &target_owner_id,
            ],
        )
        .await
        .map_err(map_fleet_insert_error)?;
    let fleet_id = inserted.get::<_, i32>("id");
    let (ship_types, counts): (Vec<&str>, Vec<i64>) = fleet
        .ships
        .iter()
        .map(|(ship_type, count)| (ship_type.as_str(), *count))
        .unzip();
    transaction
        .execute(
            "INSERT INTO fleet_mission_ships (fleet_id, ship_type, initial_count, current_count)
             SELECT $1, ship_type, count, count
             FROM unnest($2::TEXT[], $3::BIGINT[]) AS sent (ship_type, count)",
            &[&fleet_id, &ship_types, &counts],
        )
        .await
        .map_err(map_fleet_db_error)?;
    append_fleet_event(
        transaction,
        fleet.universe_id,
        fleet_id,
        "launch:dispatched",
        "dispatched",
        0,
        Some(fleet.user_id),
        serde_json::json!({
            "missionType": fleet.mission_type.as_str(),
            "targetKind": fleet.target_kind.as_str(),
            "target": {
                "galaxy": fleet.target_coordinates.galaxy,
                "system": fleet.target_coordinates.system,
                "position": fleet.target_coordinates.position
            },
            "distance": fleet.plan.distance,
            "durationSeconds": fleet.plan.travel_time_seconds,
            "holdSeconds": fleet.plan.applied_hold_seconds,
            "movementFuelConsumed": fleet.plan.movement_fuel_required,
            "holdingFuelConsumed": fleet.plan.holding_fuel_required,
            "fuelConsumed": fleet.plan.fuel_required,
            "cargoCapacity": fleet.plan.cargo_capacity
        }),
    )
    .await?;
    let mut activity = serde_json::json!({
        "fleetId": fleet_id,
        "missionType": fleet.mission_type.as_str(),
        "commandId": fleet.command_id
    });
    if let Some(review) = &fleet.bashing {
        activity["bashing"] = review.clone();
    }
    transaction
        .execute(
            "INSERT INTO player_activity_log
                (user_id, activity_type, activity_data, planet_id)
             VALUES ($1, 'fleet_dispatch', $2, $3)",
            &[&fleet.user_id, &Json(&activity), &fleet.source.planet_id],
        )
        .await
        .map_err(map_fleet_db_error)?;
    Ok((fleet_id, inserted.get("actual_arrival")))
}

pub(crate) async fn launch_time(transaction: &Transaction<'_>) -> Result<i64, FleetWriteError> {
    transaction
        .query_one("SELECT unix_seconds(clock_timestamp()) AS now", &[])
        .await
        .map(|row| row.get("now"))
        .map_err(map_fleet_db_error)
}

/// Every check and calculation of a launch, on locked rows.
async fn prepare_launch(
    transaction: &Transaction<'_>,
    input: &FleetLaunchInput,
    account: &AccountState,
    target_owner: Option<i32>,
) -> Result<PreparedLaunch, FleetWriteError> {
    let config = load_fleet_server_config(transaction, account.universe_id).await?;
    let source = lock_source_location(transaction, input, account).await?;
    let mission_type = parse_player_mission(&input.mission_type)?;
    if mission_type == FleetMissionType::AcsAttack {
        return Err(FleetWriteError::Invalid(
            "a joint attack is opened from an attack that is already on its way".to_string(),
        ));
    }
    let target_kind = input
        .target_kind
        .parse::<FleetTargetKind>()
        .map_err(FleetWriteError::Invalid)?;
    let target = lock_and_validate_target(
        transaction,
        input,
        account,
        mission_type,
        target_kind,
        &config,
    )
    .await?;
    if target
        .as_ref()
        .is_some_and(|location| Some(location.owner_id) != target_owner)
    {
        // The planet was settled or changed hands before its owner was locked.
        return Err(FleetWriteError::Retryable(
            "the target changed during the launch".to_string(),
        ));
    }

    let bashing =
        super::bash::check(transaction, account, input, mission_type, target.as_ref()).await?;
    ensure_fleet_slots(transaction, account, &source, &config).await?;
    if mission_type == FleetMissionType::Expedition {
        ensure_expedition_slot(transaction, account).await?;
    }
    if let (FleetMissionType::Espionage, Some(target)) = (mission_type, &target) {
        ensure_espionage_limits(transaction, account, target.owner_id, &config).await?;
    }
    if let Some(target) = &target {
        ensure_bot_limits(transaction, account.user_id, target.owner_id, mission_type).await?;
        // A colony may have changed hands between scouting and dispatch.
        // Validate the precise report chosen by the worker under the launch locks.
        if mission_type == FleetMissionType::Attack
            && input
                .command_id
                .starts_with(&format!("bot-{}-", account.user_id))
        {
            let allowed: bool = transaction.query_one(
                "SELECT NOT EXISTS (SELECT 1 FROM bots WHERE user_id = $1) OR EXISTS (
                    SELECT 1 FROM bot_turns t JOIN bots b USING (user_id)
                    JOIN espionage_reports r ON r.spy_id = t.user_id AND r.id = (t.action->>'reportId')::INTEGER
                    WHERE t.user_id = $1 AND t.state = 'planned' AND t.action->>'mission' = 'attack'
                      AND 'bot-' || t.user_id || '-' || t.turn = $2
                      AND b.state = 'active' AND COALESCE((b.capabilities->>'attack')::BOOLEAN, TRUE)
                      AND r.target_owner_id = $3 AND r.universe_id = $4 AND r.target_kind = 'planet'
                      AND (r.target_galaxy, r.target_system, r.target_position) = ($5, $6, $7)
                      AND r.created_at BETWEEN clock_timestamp() - INTERVAL '30 minutes' AND clock_timestamp()
                      AND jsonb_typeof(r.ships) = 'object' AND jsonb_typeof(r.defenses) = 'object')",
                &[&account.user_id, &input.command_id, &target.owner_id, &account.universe_id,
                  &input.target_galaxy, &input.target_system, &input.target_position],
            ).await.map_err(map_fleet_db_error)?.get(0);
            if !allowed {
                return Err(FleetWriteError::TargetProtected);
            }
        }
    }
    ensure_destroy_pause(transaction, account.user_id, mission_type, target.as_ref()).await?;
    ensure_source_inventory(&source, &input.ships)?;
    let (plan, cargo) = plan_flight(
        transaction,
        input,
        account,
        &config,
        &source.coordinates,
        mission_type,
        target_kind,
    )
    .await?;
    ensure_source_resources(&source, &cargo, plan.fuel_required)?;
    if let (FleetMissionType::Transport, Some(target)) = (mission_type, &target) {
        if let Some(reason) = super::transfer::check(
            transaction,
            account.universe_id,
            account.user_id,
            target.owner_id,
            [cargo.metal, cargo.crystal, cargo.deuterium],
            None,
        )
        .await?
        {
            return Err(FleetWriteError::Invalid(reason.to_string()));
        }
    }
    Ok(PreparedLaunch {
        black_hole_percent: config.rules.expedition_weights.black_hole,
        bashing,
        mission_type,
        target_kind,
        source,
        target,
        cargo,
        plan,
    })
}

async fn preview_schedule(
    transaction: &Transaction<'_>,
    input: &FleetLaunchInput,
    launch: &PreparedLaunch,
) -> Result<FleetPreview, FleetWriteError> {
    let now_unix = launch_time(transaction).await?;
    let plan = &launch.plan;
    let schedule = join_schedule(
        transaction,
        input,
        now_unix,
        now_unix + plan.travel_time_seconds,
    )
    .await?;
    let deadlines = transaction.query_one(
            "SELECT unix_seconds(play_deadline(play_hours,to_timestamp($2::bigint),to_timestamp($3::bigint))),
                    unix_seconds(play_deadline(play_hours,to_timestamp($2::bigint),to_timestamp($4::bigint))),
                    unix_seconds(play_deadline(play_hours,to_timestamp($2::bigint),to_timestamp($5::bigint)))
             FROM universes WHERE id=$1",
            &[&input.universe_id, &now_unix, &schedule.arrival,
              &(schedule.arrival + plan.applied_hold_seconds + plan.travel_time_seconds), &schedule.latest_departure],
        ).await.map_err(map_fleet_db_error)?;
    let arrives_at_unix = deadlines.get(0);
    Ok(FleetPreview {
        black_hole_percent: (launch.mission_type == FleetMissionType::Expedition)
            .then_some(launch.black_hole_percent),
        now_unix,
        arrives_at_unix,
        returns_at_unix: (launch.mission_type != FleetMissionType::Deploy)
            .then(|| deadlines.get(1)),
        latest_departure_unix: deadlines.get(2),
        distance: plan.distance,
        fleet_speed: plan.fleet_speed,
        duration_seconds: plan.travel_time_seconds,
        hold_seconds: plan.applied_hold_seconds,
        fuel_required: plan.fuel_required,
        cargo_capacity: plan.cargo_capacity,
        free_cargo: plan.usable_cargo_capacity
            - launch.cargo.metal
            - launch.cargo.crystal
            - launch.cargo.deuterium,
    })
}

async fn plan_flight(
    transaction: &Transaction<'_>,
    input: &FleetLaunchInput,
    account: &AccountState,
    config: &FleetServerConfig,
    origin: &Coordinates,
    mission_type: FleetMissionType,
    target_kind: FleetTargetKind,
) -> Result<(AuthoritativeMissionPlan, Resources), FleetWriteError> {
    if input.speed_percent % 10 != 0 {
        return Err(FleetWriteError::Invalid(
            "speed must be 10 to 100 percent in steps of 10".to_string(),
        ));
    }
    let composition = FleetComposition::from_map(
        input
            .ships
            .iter()
            .map(|(ship_type, count)| (ship_type.clone(), *count))
            .collect::<HashMap<_, _>>(),
    );
    let cargo = Resources::new(
        input.cargo_metal,
        input.cargo_crystal,
        input.cargo_deuterium,
    );
    let mut movement = config.movement(input.speed_percent, input.hold_seconds);
    let faster = premium_bonuses(&**transaction, account.user_id)
        .await
        .map_err(map_fleet_db_error)?
        .fleet_speed_percent;
    movement.fleet_speed_multiplier_milli =
        (f64::from(movement.fleet_speed_multiplier_milli) * (1.0 + faster.max(0.0) / 100.0)) as i32;
    let plan = plan_mission(
        MissionRequest {
            mission_type,
            target_kind,
            origin,
            target: &Coordinates::new(
                input.target_galaxy,
                input.target_system,
                input.target_position,
            ),
            composition: &composition,
            cargo: &cargo,
        },
        account.drives,
        movement,
    )
    .map_err(|error| FleetWriteError::Invalid(error.0))?
    .base;
    Ok((plan, cargo))
}

/// Trade and treasury fleets carry what others have agreed to, so only the
/// server launches them, whatever route an order comes by (FLT-001).
fn parse_player_mission(name: &str) -> Result<FleetMissionType, FleetWriteError> {
    let mission_type = name
        .parse::<FleetMissionType>()
        .map_err(FleetWriteError::Invalid)?;
    if !mission_type.is_player_order() {
        return Err(FleetWriteError::Invalid(format!(
            "{} fleets cannot be launched directly",
            mission_type.as_str()
        )));
    }
    Ok(mission_type)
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

/// Lock players in the order of their ids. Every fleet transaction takes these
/// locks before any planet or moon, so two players who attack each other wait
/// instead of deadlocking.
pub(crate) async fn lock_players(
    transaction: &Transaction<'_>,
    user_ids: &[i32],
) -> Result<(), FleetWriteError> {
    // Rows that only refer to a player, such as notifications, are not blocked.
    transaction
        .query(
            "SELECT id FROM users WHERE id = ANY($1) ORDER BY id FOR NO KEY UPDATE",
            &[&user_ids],
        )
        .await
        .map(|_| ())
        .map_err(map_fleet_db_error)
}

/// Lock the sender and the owner of the target, if there is one.
async fn lock_launch_players(
    transaction: &Transaction<'_>,
    input: &FleetLaunchInput,
) -> Result<(AccountState, Option<i32>), FleetWriteError> {
    let target_owner = transaction
        .query_opt(
            "SELECT user_id FROM planets
             WHERE universe_id = $1 AND galaxy = $2 AND system = $3 AND position = $4",
            &[
                &input.universe_id,
                &input.target_galaxy,
                &input.target_system,
                &input.target_position,
            ],
        )
        .await
        .map_err(map_fleet_db_error)?
        .map(|row| row.get::<_, i32>("user_id"));
    let mut players = vec![parse_i32(&input.user_id)?];
    players.extend(target_owner);
    lock_players(transaction, &players).await?;
    let account = lock_launch_account(transaction, input).await?;
    Ok((account, target_owner))
}

pub(crate) async fn lock_launch_account(
    transaction: &Transaction<'_>,
    input: &FleetLaunchInput,
) -> Result<AccountState, FleetWriteError> {
    lock_account(transaction, parse_i32(&input.user_id)?, input.universe_id).await
}

/// Why nothing of this player is found in this universe. A request can wait for
/// rows that a merge is moving, and must not hear then that they do not exist.
pub(crate) async fn player_is_elsewhere(
    transaction: &Transaction<'_>,
    user_id: i32,
    universe_id: i64,
) -> FleetWriteError {
    match transaction
        .query_opt(
            "SELECT 1 FROM users WHERE id = $1 AND universe_id <> $2",
            &[&user_id, &universe_id],
        )
        .await
    {
        Ok(Some(_)) => {
            FleetWriteError::Retryable("the player has changed over in a merge".to_string())
        }
        Ok(None) => FleetWriteError::NotFound,
        Err(error) => map_fleet_db_error(error),
    }
}

/// The row of a player who may give orders to fleets now.
pub(crate) async fn lock_account(
    transaction: &Transaction<'_>,
    user_id: i32,
    universe_id: i64,
) -> Result<AccountState, FleetWriteError> {
    let row = transaction
        .query_opt(
            "SELECT users.id, users.universe_id,
                    COALESCE(scores.total_score, 0)::BIGINT AS score,
                    COALESCE(research.computer_technology, 0) AS computer_technology,
                    COALESCE(research.astrophysics, 0) AS astrophysics,
                    COALESCE(research.combustion_drive, 0) AS combustion_drive,
                    COALESCE(research.impulse_drive, 0) AS impulse_drive,
                    COALESCE(research.hyperspace_drive, 0) AS hyperspace_drive,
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
             FOR NO KEY UPDATE OF users",
            &[&user_id, &universe_id],
        )
        .await
        .map_err(map_fleet_db_error)?;
    let Some(row) = row else {
        return Err(player_is_elsewhere(transaction, user_id, universe_id).await);
    };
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
        score: row.get("score"),
        computer_technology: row.get("computer_technology"),
        astrophysics: row.get("astrophysics"),
        drives: DriveLevels {
            combustion: row.get("combustion_drive"),
            impulse: row.get("impulse_drive"),
            hyperspace: row.get("hyperspace_drive"),
        },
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

// Each of the four lock queries has a fixed projection. Build its text once
// per call site; the transaction still binds and locks the current rows.
macro_rules! location_sql {
    ($select:literal, $alias:literal) => {{
        static SQL: std::sync::LazyLock<String> = std::sync::LazyLock::new(|| {
            format!(
                $select,
                location_ship_select($alias),
                location_defense_select($alias)
            )
        });
        SQL.as_str()
    }};
}

pub(crate) async fn lock_source_location(
    transaction: &Transaction<'_>,
    input: &FleetLaunchInput,
    account: &AccountState,
) -> Result<LocationState, FleetWriteError> {
    let planet_id = parse_i32(&input.origin_planet_id)?;
    match input.source_kind {
        FleetSourceKind::Planet => {
            let row = transaction
                .query_opt(
                    location_sql!(
                        "SELECT p.id AS planet_id, NULL::INTEGER AS moon_id, p.user_id,
                                p.universe_id, p.galaxy, p.system, p.position,
                                COALESCE(p.metal, 0)::BIGINT AS metal,
                                COALESCE(p.crystal, 0)::BIGINT AS crystal,
                                COALESCE(p.deuterium, 0)::BIGINT AS deuterium,
                                NULL::INTEGER AS moon_diameter,
                                COALESCE(score.total_score, 0)::BIGINT AS owner_score,
                                FALSE AS owner_restricted, FALSE AS owner_vacation,
                                COALESCE(p.solar_satellite, 0)::BIGINT AS solar_satellite,
                                p.excavator,
                                {}, {}
                         FROM planets AS p
                         JOIN users AS u ON u.id = p.user_id AND u.universe_id = p.universe_id
                         LEFT JOIN player_scores AS score ON score.user_id = u.id
                         WHERE p.id = $1 AND p.user_id = $2 AND p.universe_id = $3
                         FOR UPDATE OF p",
                        "p"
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
                    location_sql!(
                        "SELECT p.id AS planet_id, m.id AS moon_id, m.user_id,
                                m.universe_id, p.galaxy, p.system, p.position,
                                m.metal, m.crystal, m.deuterium, m.diameter AS moon_diameter,
                                COALESCE(score.total_score, 0)::BIGINT AS owner_score,
                                FALSE AS owner_restricted, FALSE AS owner_vacation,
                                COALESCE(m.solar_satellite, 0)::BIGINT AS solar_satellite,
                                0::BIGINT AS excavator,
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
                        "m"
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

pub(crate) async fn require_attack_age(
    transaction: &Transaction<'_>,
    user_id: i32,
) -> Result<(), FleetWriteError> {
    if let Some(wait) = crate::account_age::wait(transaction, user_id, crate::account_age::ATTACK)
        .await
        .map_err(map_fleet_db_error)?
    {
        return Err(FleetWriteError::AccountTooNew(wait));
    }
    Ok(())
}

async fn lock_and_validate_target(
    transaction: &Transaction<'_>,
    input: &FleetLaunchInput,
    account: &AccountState,
    mission_type: FleetMissionType,
    target_kind: FleetTargetKind,
    config: &FleetServerConfig,
) -> Result<Option<LocationState>, FleetWriteError> {
    // Also used for missile previews and launches via admit_attack.
    if is_hostile_mission(mission_type) && mission_type != FleetMissionType::Espionage {
        require_attack_age(transaction, account.user_id).await?;
    }
    if mission_type == FleetMissionType::AcsJoin {
        validate_join(transaction, input, account, &config.rules).await?;
    } else if input.acs_group_id.is_some() {
        return Err(FleetWriteError::Invalid(
            "only a fleet that joins an attack names its group".to_string(),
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
            if planet_count >= planet_limit(account.astrophysics) {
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
            let allowed = target.owner_id != account.user_id
                && alliance_attack_rule(&**transaction, account.user_id, target.owner_id)
                    .await
                    .map_err(alliance_rule_error)?
                    == AttackRule::Allowed;
            if !allowed {
                return Err(FleetWriteError::Invalid(
                    "hostile mission cannot target self or an ally".to_string(),
                ));
            }
            if config.rules.noob_protection_enabled {
                let policy = transaction.query_one(
                    "SELECT c.*, c.truce_hours > 0 AND
                         GREATEST(a.created_at, d.created_at) > now() - c.truce_hours * interval '1 hour' AS truce,
                         c.inactive_days > 0 AND
                         GREATEST(d.last_login_at, d.last_login, d.created_at)
                             <= now() - c.inactive_days * interval '1 day' AS inactive
                     FROM combat_policy($1) c, users a, users d
                     WHERE a.id = $2 AND d.id = $3",
                    &[&account.universe_id, &account.user_id, &target.owner_id],
                ).await.map_err(map_fleet_db_error)?;
                let low = account.score.min(target.owner_score).max(0);
                let high = account.score.max(target.owner_score);
                let second_tier = low >= config.rules.noob_protection_points
                    && low < i64::from(policy.get::<_, i32>("extended_points"))
                    && high
                        > low
                            .saturating_mul(i64::from(policy.get::<_, i32>("extended_multiplier")));
                if (mission_type != FleetMissionType::Espionage || policy.get("espionage"))
                    && !policy.get::<_, bool>("inactive")
                    && (policy.get("truce")
                        || second_tier
                        || is_score_protected(account.score, target.owner_score, config))
                {
                    return Err(FleetWriteError::TargetProtected);
                }
            }
        }
        if matches!(mission_type, FleetMissionType::Deploy) && target.owner_id != account.user_id {
            return Err(FleetWriteError::Invalid(
                "deploy missions require a self-owned destination".to_string(),
            ));
        }
        if matches!(mission_type, FleetMissionType::AcsDefend) {
            config.rules.require_joint_defence(input.hold_seconds)?;
            if target.owner_id != account.user_id {
                ensure_verified(transaction, account.user_id).await?;
                if !config
                    .rules
                    .acs_ally(&**transaction, account.user_id, target.owner_id)
                    .await?
                {
                    return Err(FleetWriteError::Invalid(
                        "ships can only hold at your own planets and those of allies".to_string(),
                    ));
                }
            }
            check_holding_places(
                transaction,
                target.planet_id,
                config.rules.acs_max_holding_fleets,
            )
            .await?;
        }
    }
    Ok(location)
}

/// The target of an attack that every rule for attack fleets allows.
pub(crate) struct AdmittedAttack {
    pub(crate) target: LocationState,
    pub(crate) impulse_drive: i32,
    pub(crate) config: FleetServerConfig,
}

/// Apply the rules of an attack launch to an attack on a planet that is not
/// flown by ships: state of the account, protection, vacation, alliances and
/// the state of the universe.
///
/// It locks the players, then the target. Lock both players and then the
/// starting planet before the call, which gives the order of a fleet launch.
/// It changes nothing: no fleet slot is used, and no limit is counted.
pub(crate) async fn admit_attack(
    transaction: &Transaction<'_>,
    user_id: i32,
    universe_id: i64,
    coordinates: &Coordinates,
) -> Result<AdmittedAttack, FleetWriteError> {
    let input = FleetLaunchInput {
        user_id: user_id.to_string(),
        universe_id,
        command_id: String::new(),
        mission_type: FleetMissionType::Attack.as_str().to_string(),
        source_kind: FleetSourceKind::Planet,
        origin_planet_id: String::new(),
        origin_moon_id: None,
        target_kind: FleetTargetKind::Planet.as_str().to_string(),
        target_galaxy: coordinates.galaxy,
        target_system: coordinates.system,
        target_position: coordinates.position,
        acs_group_id: None,
        ships: BTreeMap::new(),
        cargo_metal: 0,
        cargo_crystal: 0,
        cargo_deuterium: 0,
        speed_percent: 100,
        hold_seconds: 0,
    };
    let (account, target_owner) = lock_launch_players(transaction, &input).await?;
    let config = load_fleet_server_config(transaction, universe_id).await?;
    let target = lock_and_validate_target(
        transaction,
        &input,
        &account,
        FleetMissionType::Attack,
        FleetTargetKind::Planet,
        &config,
    )
    .await?
    .ok_or(FleetWriteError::NotFound)?;
    if Some(target.owner_id) != target_owner {
        return Err(FleetWriteError::Retryable(
            "the target changed during the launch".to_string(),
        ));
    }
    Ok(AdmittedAttack {
        target,
        impulse_drive: account.drives.impulse,
        config,
    })
}

pub(crate) fn alliance_rule_error(error: AllianceError) -> FleetWriteError {
    match error {
        AllianceError::Retryable(message) => FleetWriteError::Retryable(message),
        other => FleetWriteError::Database(other.to_string()),
    }
}

pub(crate) async fn lock_target_planet(
    transaction: &Transaction<'_>,
    universe_id: i64,
    coordinates: &Coordinates,
) -> Result<LocationState, FleetWriteError> {
    let row = transaction
        .query_opt(
            location_sql!(
                "SELECT p.id AS planet_id, NULL::INTEGER AS moon_id, p.user_id,
                        p.universe_id, p.galaxy, p.system, p.position,
                        COALESCE(p.metal, 0)::BIGINT AS metal,
                        COALESCE(p.crystal, 0)::BIGINT AS crystal,
                        COALESCE(p.deuterium, 0)::BIGINT AS deuterium,
                        NULL::INTEGER AS moon_diameter,
                        COALESCE(score.total_score, 0)::BIGINT AS owner_score,
                        (u.is_banned OR u.privacy_restriction_active
                         OR u.privacy_erasure_pending OR COALESCE(u.is_locked, FALSE)
                         OR COALESCE(u.account_status, 'active') <> 'active') AS owner_restricted,
                        u.vacation_mode AS owner_vacation,
                        COALESCE(p.solar_satellite, 0)::BIGINT AS solar_satellite,
                        p.excavator,
                        {}, {}
                 FROM planets AS p
                 JOIN users AS u ON u.id = p.user_id AND u.universe_id = p.universe_id
                 LEFT JOIN player_scores AS score ON score.user_id = u.id
                 WHERE p.universe_id = $1 AND p.galaxy = $2
                   AND p.system = $3 AND p.position = $4
                 FOR NO KEY UPDATE OF p, u",
                "p"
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
            location_sql!(
                "SELECT p.id AS planet_id, m.id AS moon_id, m.user_id,
                        m.universe_id, p.galaxy, p.system, p.position,
                        m.metal, m.crystal, m.deuterium, m.diameter AS moon_diameter,
                        COALESCE(score.total_score, 0)::BIGINT AS owner_score,
                        (u.is_banned OR u.privacy_restriction_active
                         OR u.privacy_erasure_pending OR COALESCE(u.is_locked, FALSE)
                         OR COALESCE(u.account_status, 'active') <> 'active') AS owner_restricted,
                        u.vacation_mode AS owner_vacation,
                        COALESCE(m.solar_satellite, 0)::BIGINT AS solar_satellite,
                        0::BIGINT AS excavator,
                        {}, {}
                 FROM moons AS m
                 JOIN planets AS p
                   ON p.universe_id = m.universe_id AND p.id = m.planet_id
                 JOIN users AS u ON u.id = m.user_id AND u.universe_id = m.universe_id
                 LEFT JOIN player_scores AS score ON score.user_id = u.id
                 WHERE m.universe_id = $1 AND p.galaxy = $2
                   AND p.system = $3 AND p.position = $4
                   AND m.destroyed_at IS NULL
                 FOR NO KEY UPDATE OF m, u",
                "m"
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

/// PLN-007.
pub(crate) fn planet_limit(astrophysics: i32) -> i64 {
    1 + (i64::from(astrophysics.max(0)) + 1) / 2
}

pub(crate) fn is_hostile_mission(mission_type: FleetMissionType) -> bool {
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
    if !config.rules.noob_protection_enabled {
        return false;
    }
    let multiplier = i128::from(config.rules.noob_protection_multiplier_milli);
    let attacker = i128::from(attacker_score.max(0)) * 1_000;
    let defender = i128::from(defender_score.max(0)) * 1_000;
    (defender_score < config.rules.noob_protection_points
        && attacker > multiplier * i128::from(defender_score.max(0)))
        || (attacker_score < config.rules.noob_protection_points
            && defender > multiplier * i128::from(attacker_score.max(0)))
}

pub(crate) async fn ensure_fleet_slots(
    transaction: &Transaction<'_>,
    account: &AccountState,
    source: &LocationState,
    config: &FleetServerConfig,
) -> Result<(), FleetWriteError> {
    let counts = transaction
        .query_one(
            "SELECT COUNT(*) FILTER (
                        WHERE status IN ('outbound', 'holding', 'returning')
                    )::BIGINT AS user_active,
                    COUNT(*) FILTER (
                        WHERE status IN ('outbound', 'holding', 'returning')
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
    let more = premium_bonuses(&**transaction, account.user_id)
        .await
        .map_err(map_fleet_db_error)?
        .fleet_slots;
    let user_limit = 1_i64 + i64::from(account.computer_technology.max(0)) + i64::from(more.max(0));
    if counts.get::<_, i64>("user_active") >= user_limit
        || counts.get::<_, i64>("location_active") >= config.rules.max_active_per_location
    {
        return Err(FleetWriteError::FleetSlotsExhausted);
    }
    Ok(())
}

async fn expedition_slots(
    transaction: &Transaction<'_>,
    account: &AccountState,
) -> Result<(i64, i64, bool), FleetWriteError> {
    let limit = i64::from(account.astrophysics.max(0).unsigned_abs().isqrt());
    let slots = transaction
        .query_one(
            "SELECT COUNT(*)::BIGINT AS count, active_player_class($2)='discoverer' AS discoverer FROM fleets
             WHERE universe_id = $1 AND user_id = $2 AND mission_type = 'expedition'
               AND status IN ('outbound', 'holding', 'returning')",
            &[&account.universe_id, &account.user_id],
        )
        .await
        .map_err(map_fleet_db_error)?;
    let discoverer: bool = slots.get("discoverer");
    let bonus = if limit > 0 && discoverer { 2 } else { 0 };
    Ok((limit + bonus, slots.get("count"), discoverer))
}

/// EXP-001: astrophysics 1 for one expedition, 4 for two, 9 for three.
async fn ensure_expedition_slot(
    transaction: &Transaction<'_>,
    account: &AccountState,
) -> Result<(), FleetWriteError> {
    let (limit, active, _) = expedition_slots(transaction, account).await?;
    if limit == 0 {
        return Err(FleetWriteError::Invalid(
            "an expedition needs astrophysics level 1".to_string(),
        ));
    }
    if active >= limit {
        return Err(FleetWriteError::Invalid(format!(
            "astrophysics level allows {limit} expeditions at once"
        )));
    }
    Ok(())
}

/// SEC-009 and ESP-007. Launches count, not probes, and a recalled fleet still
/// counts. The caller holds the lock on the sender, so simultaneous launches
/// see each other.
async fn ensure_espionage_limits(
    transaction: &Transaction<'_>,
    account: &AccountState,
    target_owner: i32,
    config: &FleetServerConfig,
) -> Result<(), FleetWriteError> {
    let mut wait = None;
    for (limit, seconds, target) in [
        (
            config.rules.espionage_launches_per_minute,
            ESPIONAGE_BURST_SECONDS,
            None,
        ),
        (
            config.rules.espionage_launches_per_target,
            ESPIONAGE_TARGET_SECONDS,
            Some(target_owner),
        ),
    ] {
        if limit > 0 {
            wait = wait.max(espionage_wait(transaction, account, limit, seconds, target).await?);
        }
    }
    match wait {
        Some(retry_after_seconds) => Err(FleetWriteError::RateLimited {
            retry_after_seconds,
        }),
        None => Ok(()),
    }
}

/// Seconds until fewer than `limit` launches lie in the window, if they do not
/// now: until the newest `limit`-th launch leaves it.
async fn espionage_wait(
    transaction: &Transaction<'_>,
    account: &AccountState,
    limit: i64,
    window_seconds: i64,
    target_owner: Option<i32>,
) -> Result<Option<i64>, FleetWriteError> {
    transaction
        .query_opt(
            "SELECT GREATEST(1, seconds_left(departed_at, $3::BIGINT)) AS wait
             FROM fleets
             WHERE universe_id = $1 AND user_id = $2 AND mission_type = 'espionage'
               AND departed_at > clock_timestamp() - $3::BIGINT * INTERVAL '1 second'
               AND ($4::INTEGER IS NULL OR target_owner_id = $4)
             ORDER BY departed_at DESC, id DESC
             OFFSET $5 LIMIT 1",
            &[
                &account.universe_id,
                &account.user_id,
                &window_seconds,
                &target_owner,
                &(limit - 1),
            ],
        )
        .await
        .map(|row| row.map(|row| row.get("wait")))
        .map_err(map_fleet_db_error)
}

pub(crate) fn ensure_source_inventory(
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

pub(crate) fn ensure_source_resources(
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

pub(crate) async fn deduct_launch_inventory(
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
    if ships
        .keys()
        .any(|ship_type| !SHIP_TYPES.contains(&ship_type.as_str()))
    {
        return Err(FleetWriteError::Invalid(
            "unsupported ship type".to_string(),
        ));
    }
    let changed = change_ships(transaction, table, location_id, |ship_type| {
        -ships.get(ship_type).copied().unwrap_or(0)
    })
    .await
    .map_err(map_fleet_db_error)?;
    if changed {
        Ok(())
    } else {
        Err(FleetWriteError::InsufficientShips)
    }
}

fn map_fleet_insert_error(error: tokio_postgres::Error) -> FleetWriteError {
    if error.code() == Some(&SqlState::UNIQUE_VIOLATION) {
        FleetWriteError::IdempotencyConflict
    } else {
        map_fleet_db_error(error)
    }
}
