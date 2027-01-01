//! Recall and the return leg.

use game_fleet::recall_return_duration_seconds;

use super::acs::in_group;
use super::arrival::{add_resources, add_ships};
use super::notices::{
    append_fleet_event, notify_player, tell_attack_is_over, Notice, NoticeSubject,
};
use super::trade::settle_recalled_delivery;
use super::types::{
    db_error_text, map_fleet_db_error, mission_origin_json, parse_i32, ClaimedMission,
    FleetMissionRow, FleetWriteError,
};
use crate::cached::{Cached, Transaction};
use crate::{Database, DbResult};

impl Database {
    pub async fn recall_fleet(
        &self,
        user_id: &str,
        universe_id: i64,
        fleet_id: &str,
    ) -> Result<FleetMissionRow, FleetWriteError> {
        let user_id = parse_i32(user_id)?;
        let fleet_id = parse_i32(fleet_id)?;
        let mut client = self
            .pool
            .get()
            .await
            .map_err(|error| FleetWriteError::Database(error.to_string()))?;
        let transaction = client.transaction().await.map_err(map_fleet_db_error)?;
        turn_fleet_round(&transaction, universe_id, user_id, fleet_id, Some(user_id)).await?;
        transaction.commit().await.map_err(map_fleet_db_error)?;
        // As in a launch: never hold one connection while waiting for another.
        drop(client);
        self.fleet_mission_for_user(&user_id.to_string(), universe_id, &fleet_id.to_string())
            .await
            .map_err(FleetWriteError::Database)?
            .ok_or(FleetWriteError::NotFound)
    }
}

/// Turns an outbound fleet round, or ends the stay of one that holds for an ally
/// (FLT-016). `recalled_by` is shown to the player, so staff
/// are left out.
pub(crate) async fn turn_fleet_round(
    transaction: &Transaction<'_>,
    universe_id: i64,
    user_id: i32,
    fleet_id: i32,
    recalled_by: Option<i32>,
) -> Result<(), FleetWriteError> {
    let row = transaction
        .query_opt(
            "SELECT id, status, mission_type, duration_seconds,
                    unix_seconds(statement_timestamp() - play_elapsed(universe_id,departed_at,statement_timestamp())) AS departed_at_unix,
                    unix_seconds(arrives_at) AS arrives_at_unix,
                    unix_seconds(statement_timestamp()) AS now_unix,
                    phase_generation
             FROM fleets
             WHERE universe_id = $1 AND user_id = $2 AND id = $3
             FOR UPDATE",
            &[&universe_id, &user_id, &fleet_id],
        )
        .await
        .map_err(map_fleet_db_error)?
        .ok_or(FleetWriteError::NotFound)?;
    let status = row.get::<_, String>("status");
    let holds = status == "holding" && row.get::<_, String>("mission_type") == "acs_defend";
    if status != "outbound" && !holds {
        return Err(FleetWriteError::Invalid(
            "only an outbound fleet can be recalled".to_string(),
        ));
    }
    let departed_at = row.get::<_, i64>("departed_at_unix");
    let arrives_at = row.get::<_, i64>("arrives_at_unix");
    let now = row.get::<_, i64>("now_unix");
    // Also while its arrival still waits for the scheduler.
    if !holds && now >= arrives_at {
        return Err(FleetWriteError::Invalid(
            "the fleet has already arrived".to_string(),
        ));
    }
    let duration = if holds {
        row.get("duration_seconds")
    } else {
        // The clock can step back a little after the launch.
        recall_return_duration_seconds(departed_at, arrives_at, now.max(departed_at))
            .map_err(|error| FleetWriteError::Database(error.0))?
    };
    let return_at = now
        .checked_add(duration)
        .ok_or_else(|| FleetWriteError::Invalid("fleet return overflow".to_string()))?;
    settle_recalled_delivery(transaction, fleet_id).await?;
    let generation = row.get::<_, i32>("phase_generation") + 1;
    let return_at = transaction
        .query_one(
            "UPDATE fleets
             SET status = 'returning',
                 hold_resolved_at = CASE WHEN status = 'holding' THEN clock_timestamp() END,
                 recalled_at = to_timestamp(($4::BIGINT)::DOUBLE PRECISION),
                 returns_at = to_timestamp(($5::BIGINT)::DOUBLE PRECISION),
                 phase_due_at = to_timestamp(($5::BIGINT)::DOUBLE PRECISION),
                 return_time = to_timestamp(($5::BIGINT)::DOUBLE PRECISION)
                               AT TIME ZONE 'UTC',
                 phase_generation = $6,
                 resolution_owner = NULL, resolution_expires_at = NULL
             WHERE universe_id = $1 AND user_id = $2 AND id = $3
               AND status IN ('outbound', 'holding')
             RETURNING unix_seconds(returns_at)",
            &[
                &universe_id,
                &user_id,
                &fleet_id,
                &now,
                &return_at,
                &generation,
            ],
        )
        .await
        .map_err(map_fleet_db_error)?
        .get::<_, i64>(0);
    append_fleet_event(
        transaction,
        universe_id,
        fleet_id,
        &format!("recall:{generation}"),
        "recalled",
        generation,
        recalled_by,
        serde_json::json!({"recalledAt": now, "returnsAt": return_at}),
    )
    .await?;
    if !in_group(transaction, fleet_id)
        .await
        .map_err(FleetWriteError::Database)?
    {
        tell_attack_is_over(transaction, fleet_id)
            .await
            .map_err(FleetWriteError::Database)?;
    }
    Ok(())
}

/// Where a returning fleet lands: its origin; the planet below if the origin
/// was a moon that is gone; the player's first planet if that is gone or lost
/// as well (FLT-022, MOO-046).
async fn lock_landing_site(
    transaction: &Transaction<'_>,
    mission: &ClaimedMission,
) -> DbResult<(&'static str, i32)> {
    match (mission.origin_kind.as_str(), mission.origin_moon_id) {
        ("planet", _) => {}
        ("moon", Some(moon_id)) => {
            let standing = transaction
                .query_opt(
                    "SELECT id FROM moons
                     WHERE id = $1 AND user_id = $2 AND destroyed_at IS NULL
                     FOR NO KEY UPDATE",
                    &[&moon_id, &mission.user_id],
                )
                .await
                .map_err(db_error_text)?;
            if standing.is_some() {
                return Ok(("moons", moon_id));
            }
        }
        ("moon", None) => return Err("moon-origin fleet lost its moon identity".to_string()),
        _ => return Err("fleet origin kind is invalid".to_string()),
    }
    transaction
        .query_opt(
            "SELECT id FROM planets
             WHERE universe_id = $1 AND user_id = $2
             ORDER BY id = $3 DESC, id
             LIMIT 1
             FOR NO KEY UPDATE",
            &[
                &mission.universe_id,
                &mission.user_id,
                &mission.origin_planet_id,
            ],
        )
        .await
        .map_err(db_error_text)?
        .map(|row| ("planets", row.get("id")))
        .ok_or_else(|| "fleet owner has no planet to land on".to_string())
}

pub(crate) async fn restore_returning_fleet(
    transaction: &Transaction<'_>,
    mission: &ClaimedMission,
    worker_id: &str,
) -> DbResult<()> {
    let (table, location_id) = lock_landing_site(transaction, mission).await?;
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
    if mission.mission_type == game_fleet::FleetMissionType::Expedition {
        super::expedition::recover_ships(transaction, mission, table, location_id).await?;
    }
    transaction
        .execute(
            "UPDATE fleet_mission_ships SET current_count = 0 WHERE fleet_id = $1",
            &[&mission.id],
        )
        .await
        .map_err(db_error_text)?;
    // The lease was looked at when the fleet was locked, as in `persist_disposition`.
    let changed = transaction
        .execute(
            "UPDATE fleets
             SET status = 'completed', return_resolved_at = clock_timestamp(),
                 terminal_at = clock_timestamp(), cargo_metal = 0, cargo_crystal = 0,
                 cargo_deuterium = 0, resolution_owner = NULL, resolution_expires_at = NULL,
                 phase_generation = phase_generation + 1,
                 result = result || jsonb_build_object('returned', TRUE)
             WHERE id = $1 AND universe_id = $2 AND status = 'returning'
               AND phase_generation = $3 AND claim_attempt = $4
               AND resolution_owner = $5
               AND return_resolved_at IS NULL",
            &[
                &mission.id,
                &mission.universe_id,
                &mission.generation,
                &mission.claim_attempt,
                &worker_id,
            ],
        )
        .await
        .map_err(db_error_text)?;
    if changed != 1 {
        return Err("fleet return exact-once transition was lost".to_string());
    }
    append_fleet_event(
        transaction,
        mission.universe_id,
        mission.id,
        &format!("return:{}", mission.generation),
        "returned",
        mission.generation,
        None,
        serde_json::json!({
            "originKind": mission.origin_kind,
            "landedOn": if table == "moons" { "moon" } else { "planet" },
            "locationId": location_id
        }),
    )
    .await
    .map_err(|error| error.to_string())?;
    notify_player(
        transaction,
        Notice {
            user_id: mission.user_id,
            kind: "fleet_returned",
            priority: 2,
            subject: NoticeSubject::Fleet(mission.id),
            metadata: serde_json::json!({
                "event": "fleet_returned",
                "mission": mission.mission_type.as_str(),
                "origin": mission_origin_json(mission),
                "cargo": {
                    "metal": mission.cargo_metal,
                    "crystal": mission.cargo_crystal,
                    "deuterium": mission.cargo_deuterium
                }
            }),
        },
    )
    .await
    .map_err(|error| error.to_string())
}
