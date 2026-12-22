//! Mission claims, leases and arrival resolution.

use std::collections::BTreeMap;

use game_fleet::{Coordinates, FleetMissionType, FleetTargetKind};
use tokio_postgres::types::Json;
use tokio_postgres::Transaction;

use super::colonize::resolve_colonization;
use super::combat::resolve_combat_arrival;
use super::espionage::resolve_espionage;
use super::expedition::resolve_expedition;
use super::harvest::resolve_harvest;
use super::launch::{lock_target_moon, lock_target_planet};
use super::notices::append_fleet_event;
use super::returns::restore_returning_fleet;
use super::types::{
    mission_target_table_and_id, ArrivalDisposition, ClaimedMission, FleetMissionClaim,
    FleetProcessResult, LocationState, SHIP_TYPES,
};
use crate::{Database, DbResult};

const MAX_FLEET_PROCESS_BATCH: usize = 1_000;
const MAX_FLEET_LEASE_SECONDS: i64 = 15 * 60;

impl Database {
    pub async fn claim_due_fleet_missions(
        &self,
        worker_id: &str,
        limit: usize,
        lease_seconds: i64,
    ) -> DbResult<Vec<FleetMissionClaim>> {
        let worker_id = worker_id.trim();
        if worker_id.is_empty() || worker_id.len() > 160 {
            return Err("fleet worker id is outside supported bounds".to_string());
        }
        if limit == 0 || limit > MAX_FLEET_PROCESS_BATCH {
            return Err("fleet process limit is outside supported bounds".to_string());
        }
        if !(1..=MAX_FLEET_LEASE_SECONDS).contains(&lease_seconds) {
            return Err("fleet lease duration is outside supported bounds".to_string());
        }
        let client = self.pool.get().await.map_err(|error| error.to_string())?;
        let rows = client
            .query(
                "WITH due AS (
                    SELECT id
                    FROM fleets
                    WHERE status IN ('outbound', 'holding', 'returning')
                      AND phase_due_at <= clock_timestamp()
                      AND (resolution_expires_at IS NULL
                           OR resolution_expires_at <= clock_timestamp())
                    ORDER BY phase_due_at, id
                    FOR UPDATE SKIP LOCKED
                    LIMIT $1
                 )
                 UPDATE fleets AS fleet
                 SET resolution_owner = $2,
                     resolution_expires_at = clock_timestamp() +
                                             ($3::BIGINT * INTERVAL '1 second'),
                     claim_attempt = fleet.claim_attempt + 1
                 FROM due
                 WHERE fleet.id = due.id
                 RETURNING fleet.id, fleet.universe_id, fleet.user_id,
                           fleet.status, fleet.phase_generation, fleet.claim_attempt,
                           fleet.target_kind,
                           fleet.target_planet_id",
                &[&(limit as i64), &worker_id, &lease_seconds],
            )
            .await
            .map_err(|error| error.to_string())?;
        Ok(rows
            .iter()
            .map(|row| FleetMissionClaim {
                fleet_id: row.get("id"),
                universe_id: row.get("universe_id"),
                user_id: row.get("user_id"),
                phase: row.get("status"),
                generation: row.get("phase_generation"),
                claim_attempt: row.get("claim_attempt"),
                target_kind: row.get("target_kind"),
                target_planet_id: row.get("target_planet_id"),
            })
            .collect())
    }

    pub async fn process_due_fleet_missions(
        &self,
        worker_id: &str,
        limit: usize,
        lease_seconds: i64,
    ) -> DbResult<FleetProcessResult> {
        let claims = self
            .claim_due_fleet_missions(worker_id, limit, lease_seconds)
            .await?;
        let mut result = FleetProcessResult::default();
        for claim in claims {
            // Bring a planet target's lazy resource balance current before the
            // resolving transaction takes its combat/transfer lock.
            if claim.phase == "outbound" && claim.target_kind == "planet" {
                if let Some(target_planet_id) = claim.target_planet_id {
                    let owner = match self
                        .fleet_target_planet_owner(claim.universe_id, target_planet_id)
                        .await
                    {
                        Ok(Some(owner)) => owner,
                        Ok(None) => {
                            result.failed += 1;
                            let _ = self
                                .release_fleet_claim(
                                    worker_id,
                                    &claim,
                                    "target planet disappeared before resource accrual",
                                )
                                .await;
                            continue;
                        }
                        Err(error) => {
                            result.failed += 1;
                            let _ = self
                                .release_fleet_claim(
                                    worker_id,
                                    &claim,
                                    &format!("target owner lookup failed: {error}"),
                                )
                                .await;
                            continue;
                        }
                    };
                    if let Err(error) = self
                        .gameplay_planet_for_user(&owner.to_string(), &target_planet_id.to_string())
                        .await
                    {
                        result.failed += 1;
                        let _ = self
                            .release_fleet_claim(
                                worker_id,
                                &claim,
                                &format!("target resource accrual failed: {error}"),
                            )
                            .await;
                        continue;
                    }
                }
            }
            match self.process_claimed_fleet_mission(worker_id, &claim).await {
                Ok(Some(phase)) => {
                    if phase == "arrival" {
                        result.arrivals += 1;
                    } else {
                        result.returns += 1;
                    }
                    result.fleet_ids.push(claim.fleet_id.to_string());
                }
                Ok(None) => result.skipped += 1,
                Err(error) => {
                    result.failed += 1;
                    let _ = self.release_fleet_claim(worker_id, &claim, &error).await;
                }
            }
        }
        Ok(result)
    }

    async fn fleet_target_planet_owner(
        &self,
        universe_id: i64,
        planet_id: i32,
    ) -> DbResult<Option<i32>> {
        let client = self.pool.get().await.map_err(|error| error.to_string())?;
        client
            .query_opt(
                "SELECT user_id FROM planets WHERE universe_id = $1 AND id = $2",
                &[&universe_id, &planet_id],
            )
            .await
            .map(|row| row.map(|row| row.get("user_id")))
            .map_err(|error| error.to_string())
    }

    /// Resolve one previously leased mission phase. A stale, expired, or
    /// reclaimed lease is a harmless no-op, which lets workers restart safely.
    pub async fn process_claimed_fleet_mission(
        &self,
        worker_id: &str,
        claim: &FleetMissionClaim,
    ) -> DbResult<Option<&'static str>> {
        let mut client = self.pool.get().await.map_err(|error| error.to_string())?;
        let transaction = client
            .transaction()
            .await
            .map_err(|error| error.to_string())?;
        let Some(row) = transaction
            .query_opt(
                "SELECT id, universe_id, user_id, mission_type, status,
                        origin_kind, origin_planet_id, origin_moon_id,
                        target_kind, target_planet_id, target_moon_id,
                        target_galaxy, target_system, target_position, acs_group_id,
                        duration_seconds, hold_seconds, cargo_capacity,
                        cargo_metal, cargo_crystal, cargo_deuterium,
                        EXTRACT(EPOCH FROM returns_at)::BIGINT AS returns_at_unix,
                        phase_generation, claim_attempt, resolution_seed
                 FROM fleets
                 WHERE id = $1 AND universe_id = $2 AND user_id = $3
                   AND status = $4 AND phase_generation = $5
                   AND claim_attempt = $6 AND resolution_owner = $7
                   AND resolution_expires_at > clock_timestamp()
                   AND phase_due_at <= clock_timestamp()
                 FOR UPDATE",
                &[
                    &claim.fleet_id,
                    &claim.universe_id,
                    &claim.user_id,
                    &claim.phase,
                    &claim.generation,
                    &claim.claim_attempt,
                    &worker_id,
                ],
            )
            .await
            .map_err(|error| error.to_string())?
        else {
            transaction
                .commit()
                .await
                .map_err(|error| error.to_string())?;
            return Ok(None);
        };
        let seed = row.get::<_, Vec<u8>>("resolution_seed");
        let resolution_seed: [u8; 32] = seed
            .try_into()
            .map_err(|_| "fleet resolution seed is not exactly 32 bytes".to_string())?;
        let ship_rows = transaction
            .query(
                "SELECT ship_type, current_count FROM fleet_mission_ships
                 WHERE fleet_id = $1 ORDER BY ship_type FOR UPDATE",
                &[&claim.fleet_id],
            )
            .await
            .map_err(|error| error.to_string())?;
        let mission = ClaimedMission {
            id: row.get("id"),
            universe_id: row.get("universe_id"),
            user_id: row.get("user_id"),
            mission_type: row
                .get::<_, String>("mission_type")
                .parse()
                .map_err(|error: String| error)?,
            status: row.get("status"),
            origin_kind: row.get("origin_kind"),
            origin_planet_id: row.get("origin_planet_id"),
            origin_moon_id: row.get("origin_moon_id"),
            target_kind: row
                .get::<_, String>("target_kind")
                .parse()
                .map_err(|error: String| error)?,
            target_planet_id: row.get("target_planet_id"),
            target_moon_id: row.get("target_moon_id"),
            target_galaxy: row.get("target_galaxy"),
            target_system: row.get("target_system"),
            target_position: row.get("target_position"),
            acs_group_id: row.get("acs_group_id"),
            duration_seconds: row.get("duration_seconds"),
            hold_seconds: row.get("hold_seconds"),
            cargo_capacity: row.get("cargo_capacity"),
            cargo_metal: row.get("cargo_metal"),
            cargo_crystal: row.get("cargo_crystal"),
            cargo_deuterium: row.get("cargo_deuterium"),
            returns_at_unix: row.get("returns_at_unix"),
            generation: row.get("phase_generation"),
            claim_attempt: row.get("claim_attempt"),
            resolution_seed,
            ships: ship_rows
                .iter()
                .map(|ship| (ship.get("ship_type"), ship.get("current_count")))
                .collect(),
        };

        let processed_phase = match mission.status.as_str() {
            "outbound" => {
                let disposition = resolve_fleet_arrival(&transaction, &mission).await?;
                persist_arrival_disposition(&transaction, &mission, worker_id, disposition).await?;
                "arrival"
            }
            "holding" => {
                let changed = transaction
                    .execute(
                        "UPDATE fleets
                         SET status = 'returning', hold_resolved_at = clock_timestamp(),
                             phase_due_at = returns_at,
                             phase_generation = phase_generation + 1,
                             resolution_owner = NULL, resolution_expires_at = NULL
                         WHERE id = $1 AND universe_id = $2 AND status = 'holding'
                           AND phase_generation = $3 AND claim_attempt = $4
                           AND resolution_owner = $5
                           AND resolution_expires_at > clock_timestamp()",
                        &[
                            &mission.id,
                            &mission.universe_id,
                            &mission.generation,
                            &mission.claim_attempt,
                            &worker_id,
                        ],
                    )
                    .await
                    .map_err(|error| error.to_string())?;
                if changed != 1 {
                    return Err("fleet hold exact-once transition was lost".to_string());
                }
                append_fleet_event(
                    &transaction,
                    mission.universe_id,
                    mission.id,
                    &format!("hold:{}", mission.generation),
                    "hold_completed",
                    mission.generation,
                    None,
                    serde_json::json!({"holdSeconds": mission.hold_seconds}),
                )
                .await
                .map_err(|error| error.to_string())?;
                "arrival"
            }
            "returning" => {
                restore_returning_fleet(&transaction, &mission, worker_id).await?;
                "return"
            }
            _ => return Err("claimed fleet has a terminal or unknown phase".to_string()),
        };
        transaction
            .commit()
            .await
            .map_err(|error| error.to_string())?;
        Ok(Some(processed_phase))
    }

    async fn release_fleet_claim(
        &self,
        worker_id: &str,
        claim: &FleetMissionClaim,
        error: &str,
    ) -> DbResult<()> {
        let mut client = self
            .pool
            .get()
            .await
            .map_err(|pool_error| pool_error.to_string())?;
        let transaction = client
            .transaction()
            .await
            .map_err(|db_error| db_error.to_string())?;
        let reason_code = fleet_resolution_reason_code(error);
        let released = transaction
            .execute(
                "UPDATE fleets
                 SET resolution_owner = NULL, resolution_expires_at = NULL,
                     result = result || jsonb_build_object('lastResolutionReasonCode', $8::TEXT)
                 WHERE id = $1 AND universe_id = $2 AND user_id = $3
                   AND status = $4 AND phase_generation = $5 AND claim_attempt = $6
                   AND resolution_owner = $7",
                &[
                    &claim.fleet_id,
                    &claim.universe_id,
                    &claim.user_id,
                    &claim.phase,
                    &claim.generation,
                    &claim.claim_attempt,
                    &worker_id,
                    &reason_code,
                ],
            )
            .await
            .map_err(|db_error| db_error.to_string())?;
        if released == 1 {
            append_fleet_event(
                &transaction,
                claim.universe_id,
                claim.fleet_id,
                &format!(
                    "resolution_failed:{}:{}",
                    claim.generation, claim.claim_attempt
                ),
                "resolution_failed",
                claim.generation,
                None,
                serde_json::json!({"reasonCode": reason_code}),
            )
            .await
            .map_err(|event_error| event_error.to_string())?;
        }
        transaction
            .commit()
            .await
            .map_err(|db_error| db_error.to_string())
    }
}

fn fleet_resolution_reason_code(error: &str) -> &'static str {
    if error.contains("resource accrual") {
        "target_accrual_failed"
    } else if error.contains("lease") || error.contains("exact-once") {
        "lease_lost"
    } else if error.contains("target") || error.contains("location") {
        "target_unavailable"
    } else if error.contains("seed") || error.contains("persisted") {
        "persisted_contract_invalid"
    } else {
        "resolution_failed"
    }
}

async fn resolve_fleet_arrival(
    transaction: &Transaction<'_>,
    mission: &ClaimedMission,
) -> DbResult<ArrivalDisposition> {
    match mission.mission_type {
        FleetMissionType::Transport => {
            transfer_cargo_to_target(transaction, mission).await?;
            Ok(ArrivalDisposition::Returning(serde_json::json!({
                "mission": "transport",
                "delivered": {
                    "metal": mission.cargo_metal,
                    "crystal": mission.cargo_crystal,
                    "deuterium": mission.cargo_deuterium
                }
            })))
        }
        FleetMissionType::Deploy => {
            transfer_fleet_to_target(transaction, mission).await?;
            Ok(ArrivalDisposition::Completed(serde_json::json!({
                "mission": "deploy",
                "deployed": true
            })))
        }
        FleetMissionType::Espionage => resolve_espionage(transaction, mission).await,
        FleetMissionType::Colonize => resolve_colonization(transaction, mission).await,
        FleetMissionType::Harvest => resolve_harvest(transaction, mission).await,
        FleetMissionType::Expedition => resolve_expedition(transaction, mission).await,
        FleetMissionType::Attack | FleetMissionType::AcsAttack | FleetMissionType::AcsJoin => {
            resolve_combat_arrival(transaction, mission, false).await
        }
        FleetMissionType::Destroy => resolve_combat_arrival(transaction, mission, true).await,
        FleetMissionType::AcsDefend => Ok(ArrivalDisposition::Holding(serde_json::json!({
            "mission": "acs_defend",
            "holdSeconds": mission.hold_seconds,
            "orbitEndsAt": mission.returns_at_unix - mission.duration_seconds
        }))),
    }
}

async fn persist_arrival_disposition(
    transaction: &Transaction<'_>,
    mission: &ClaimedMission,
    worker_id: &str,
    disposition: ArrivalDisposition,
) -> DbResult<()> {
    let (status, event_type, result) = match disposition {
        ArrivalDisposition::Returning(result) => ("returning", "arrival_resolved", result),
        ArrivalDisposition::Holding(result) => ("holding", "hold_started", result),
        ArrivalDisposition::Completed(result) => ("completed", "mission_completed", result),
        ArrivalDisposition::Destroyed(result) => ("destroyed", "fleet_destroyed", result),
    };
    let changed = match status {
        "returning" => {
            transaction
                .execute(
                    "UPDATE fleets
                     SET status = 'returning', arrival_resolved_at = clock_timestamp(),
                         phase_due_at = returns_at, phase_generation = phase_generation + 1,
                         result = $6,
                         resolution_owner = NULL, resolution_expires_at = NULL
                     WHERE id = $1 AND universe_id = $2 AND status = 'outbound'
                       AND phase_generation = $3 AND claim_attempt = $4
                       AND resolution_owner = $5
                       AND resolution_expires_at > clock_timestamp()
                       AND arrival_resolved_at IS NULL",
                    &[
                        &mission.id,
                        &mission.universe_id,
                        &mission.generation,
                        &mission.claim_attempt,
                        &worker_id,
                        &Json(&result),
                    ],
                )
                .await
        }
        "holding" => {
            transaction
                .execute(
                    "UPDATE fleets
                     SET status = 'holding', arrival_resolved_at = clock_timestamp(),
                         phase_due_at = returns_at -
                             make_interval(secs => duration_seconds::DOUBLE PRECISION),
                         phase_generation = phase_generation + 1, result = $6,
                         resolution_owner = NULL, resolution_expires_at = NULL
                     WHERE id = $1 AND universe_id = $2 AND status = 'outbound'
                       AND phase_generation = $3 AND claim_attempt = $4
                       AND resolution_owner = $5
                       AND resolution_expires_at > clock_timestamp()
                       AND arrival_resolved_at IS NULL",
                    &[
                        &mission.id,
                        &mission.universe_id,
                        &mission.generation,
                        &mission.claim_attempt,
                        &worker_id,
                        &Json(&result),
                    ],
                )
                .await
        }
        "completed" => {
            transaction
                .execute(
                    "UPDATE fleets
                         SET status = 'completed', arrival_resolved_at = clock_timestamp(),
                         return_resolved_at = clock_timestamp(), terminal_at = clock_timestamp(),
                         phase_generation = phase_generation + 1, result = $6,
                         resolution_owner = NULL, resolution_expires_at = NULL
                     WHERE id = $1 AND universe_id = $2 AND status = 'outbound'
                       AND phase_generation = $3 AND claim_attempt = $4
                       AND resolution_owner = $5
                       AND resolution_expires_at > clock_timestamp()
                       AND arrival_resolved_at IS NULL",
                    &[
                        &mission.id,
                        &mission.universe_id,
                        &mission.generation,
                        &mission.claim_attempt,
                        &worker_id,
                        &Json(&result),
                    ],
                )
                .await
        }
        _ => {
            transaction
                .execute(
                    "UPDATE fleets
                     SET status = 'destroyed', arrival_resolved_at = clock_timestamp(),
                         terminal_at = clock_timestamp(), cargo_metal = 0,
                         cargo_crystal = 0, cargo_deuterium = 0, result = $4,
                         phase_generation = phase_generation + 1,
                         resolution_owner = NULL, resolution_expires_at = NULL
                     WHERE id = $1 AND universe_id = $2 AND status = 'outbound'
                       AND phase_generation = $3 AND claim_attempt = $5
                       AND resolution_owner = $6
                       AND resolution_expires_at > clock_timestamp()
                       AND arrival_resolved_at IS NULL",
                    &[
                        &mission.id,
                        &mission.universe_id,
                        &mission.generation,
                        &Json(&result),
                        &mission.claim_attempt,
                        &worker_id,
                    ],
                )
                .await
        }
    }
    .map_err(|error| error.to_string())?;
    if changed != 1 {
        return Err("fleet arrival exact-once transition was lost".to_string());
    }
    append_fleet_event(
        transaction,
        mission.universe_id,
        mission.id,
        &format!("arrival:{}", mission.generation),
        event_type,
        mission.generation,
        None,
        result,
    )
    .await
    .map_err(|error| error.to_string())
}

pub(crate) async fn add_resources(
    transaction: &Transaction<'_>,
    table: &str,
    location_id: i32,
    metal: i64,
    crystal: i64,
    deuterium: i64,
) -> DbResult<()> {
    let updated = transaction
        .execute(
            &format!(
                "UPDATE {table} SET metal = metal + $2, crystal = crystal + $3,
                                    deuterium = deuterium + $4 WHERE id = $1"
            ),
            &[&location_id, &metal, &crystal, &deuterium],
        )
        .await
        .map_err(|error| error.to_string())?;
    if updated == 1 {
        Ok(())
    } else {
        Err("fleet location disappeared during resolution".to_string())
    }
}

pub(crate) async fn add_ships(
    transaction: &Transaction<'_>,
    table: &str,
    location_id: i32,
    ships: &BTreeMap<String, i64>,
) -> DbResult<()> {
    for (ship_type, count) in ships {
        if !SHIP_TYPES.contains(&ship_type.as_str()) || *count < 0 {
            return Err("fleet contains an unsupported persisted ship".to_string());
        }
        let updated = transaction
            .execute(
                &format!("UPDATE {table} SET {ship_type} = {ship_type} + $2 WHERE id = $1"),
                &[&location_id, count],
            )
            .await
            .map_err(|error| error.to_string())?;
        if updated != 1 {
            return Err("fleet destination disappeared during ship transfer".to_string());
        }
    }
    Ok(())
}

async fn transfer_cargo_to_target(
    transaction: &Transaction<'_>,
    mission: &ClaimedMission,
) -> DbResult<()> {
    let (table, location_id) = mission_target_table_and_id(mission)?;
    add_resources(
        transaction,
        table,
        location_id,
        mission.cargo_metal,
        mission.cargo_crystal,
        mission.cargo_deuterium,
    )
    .await?;
    transaction
        .execute(
            "UPDATE fleets SET cargo_metal = 0, cargo_crystal = 0, cargo_deuterium = 0
             WHERE id = $1",
            &[&mission.id],
        )
        .await
        .map_err(|error| error.to_string())?;
    Ok(())
}

async fn transfer_fleet_to_target(
    transaction: &Transaction<'_>,
    mission: &ClaimedMission,
) -> DbResult<()> {
    let (table, location_id) = mission_target_table_and_id(mission)?;
    add_resources(
        transaction,
        table,
        location_id,
        mission.cargo_metal,
        mission.cargo_crystal,
        mission.cargo_deuterium,
    )
    .await?;
    add_ships(transaction, table, location_id, &mission.ships).await?;
    transaction
        .execute(
            "UPDATE fleet_mission_ships SET current_count = 0 WHERE fleet_id = $1",
            &[&mission.id],
        )
        .await
        .map_err(|error| error.to_string())?;
    transaction
        .execute(
            "UPDATE fleets SET cargo_metal = 0, cargo_crystal = 0, cargo_deuterium = 0
             WHERE id = $1",
            &[&mission.id],
        )
        .await
        .map_err(|error| error.to_string())?;
    Ok(())
}

pub(crate) async fn lock_resolution_target(
    transaction: &Transaction<'_>,
    mission: &ClaimedMission,
) -> DbResult<LocationState> {
    let coordinates = Coordinates::new(
        mission.target_galaxy,
        mission.target_system,
        mission.target_position,
    );
    match mission.target_kind {
        FleetTargetKind::Planet => {
            lock_target_planet(transaction, mission.universe_id, &coordinates)
                .await
                .map_err(|error| error.to_string())
        }
        FleetTargetKind::Moon => lock_target_moon(transaction, mission.universe_id, &coordinates)
            .await
            .map_err(|error| error.to_string()),
        _ => Err("mission target is not a planet or moon".to_string()),
    }
}
