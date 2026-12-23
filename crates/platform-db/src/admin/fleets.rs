//! Fleets, failed orders and the place of a planet (ACT-008, ACT-009).

use game_fleet::FleetMissionType;
use serde_json::json;
use tokio_postgres::error::SqlState;

use super::{tell_player, Done, Work};
use crate::fleet::attempts::{turn_back, MAX_FLEET_ATTEMPTS};
use crate::fleet::returns::turn_fleet_round;
use crate::gameplay::queue::pay_failed_order;
use crate::gameplay::settle::lock_planet;
use crate::{load_balance_settings, GameplayCompletionKind, StaffError};

const FLEET_COLUMNS: &str = "SELECT universe_id, user_id, mission_type, status, failed_attempts,
        phase_generation, retry_at IS NOT NULL AND retry_at > clock_timestamp() AS waits,
        resolution_owner IS NOT NULL AND resolution_expires_at > clock_timestamp() AS in_work
     FROM fleets WHERE id = $1 FOR UPDATE";

struct Fleet {
    universe_id: i64,
    user_id: i32,
    mission: String,
    status: String,
    failed_attempts: i32,
    generation: i32,
    waits: bool,
}

/// Locks a fleet that no worker is busy with.
async fn lock_fleet(work: &Work<'_>, fleet_id: i32) -> Result<Fleet, StaffError> {
    let row = work
        .transaction
        .query_opt(FLEET_COLUMNS, &[&fleet_id])
        .await?
        .ok_or(StaffError::NotFound)?;
    if row.get("in_work") {
        return Err(StaffError::Conflict("fleet_is_being_resolved"));
    }
    Ok(Fleet {
        universe_id: row.get("universe_id"),
        user_id: row.get("user_id"),
        mission: row.get("mission_type"),
        status: row.get("status"),
        failed_attempts: row.get("failed_attempts"),
        generation: row.get("phase_generation"),
        waits: row.get("waits"),
    })
}

pub(super) async fn recall(work: &Work<'_>, fleet_id: i32) -> Result<Done, StaffError> {
    let fleet = lock_fleet(work, fleet_id).await?;
    // As the owner may (FLT-016): also a fleet that holds for an ally.
    let holds = fleet.status == "holding" && fleet.mission == "acs_defend";
    if fleet.status != "outbound" && !holds {
        return Err(StaffError::Conflict("fleet_not_outbound"));
    }
    turn_fleet_round(
        work.transaction,
        fleet.universe_id,
        fleet.user_id,
        fleet_id,
        None,
    )
    .await?;
    let returns_at: Option<i64> = work
        .transaction
        .query_one(
            "SELECT EXTRACT(EPOCH FROM returns_at)::BIGINT AS returns_at FROM fleets WHERE id = $1",
            &[&fleet_id],
        )
        .await?
        .get("returns_at");
    tell_player(
        work.transaction,
        fleet.user_id,
        "fleet_recalled",
        "Your fleet was recalled",
        &format!("Reason: {}", work.reason),
        json!({"fleetId": fleet_id, "mission": fleet.mission, "returnsAtUnix": returns_at,
               "reason": work.reason}),
    )
    .await?;
    Ok(Done::new(
        json!({"fleetId": fleet_id, "status": fleet.status}),
        json!({"fleetId": fleet_id, "status": "returning", "returnsAtUnix": returns_at}),
    ))
}

pub(super) async fn retry(work: &Work<'_>, fleet_id: i32) -> Result<Done, StaffError> {
    let fleet = lock_fleet(work, fleet_id).await?;
    if fleet.failed_attempts == 0 || !fleet.waits {
        return Err(StaffError::Conflict("fleet_not_waiting"));
    }
    work.transaction
        .execute(
            "UPDATE fleets SET retry_at = clock_timestamp() WHERE id = $1",
            &[&fleet_id],
        )
        .await?;
    let state = |waits: bool| {
        json!({"fleetId": fleet_id, "status": fleet.status,
               "failedAttempts": fleet.failed_attempts, "waits": waits})
    };
    Ok(Done::new(state(true), state(false)))
}

/// Only for a mission that has failed: a fleet that is well is recalled. Trade
/// and treasury transports stay, because the other half of the agreement would
/// go on without them.
pub(super) async fn send_home(work: &Work<'_>, fleet_id: i32) -> Result<Done, StaffError> {
    let fleet = lock_fleet(work, fleet_id).await?;
    if !["outbound", "holding"].contains(&fleet.status.as_str()) {
        return Err(StaffError::Conflict("fleet_not_under_way"));
    }
    if fleet.failed_attempts == 0 {
        return Err(StaffError::Conflict("fleet_not_stuck"));
    }
    let players_own = fleet
        .mission
        .parse::<FleetMissionType>()
        .is_ok_and(|mission| mission.is_player_order());
    if !players_own {
        return Err(StaffError::Conflict("agreed_delivery"));
    }
    work.transaction
        .execute(
            "UPDATE fleets SET failed_attempts = GREATEST(failed_attempts, $2), retry_at = NULL,
                    resolution_owner = NULL, resolution_expires_at = NULL,
                    resolution_started_at = NULL
             WHERE id = $1",
            &[&fleet_id, &MAX_FLEET_ATTEMPTS],
        )
        .await?;
    turn_back(
        work.transaction,
        fleet_id,
        fleet.universe_id,
        fleet.user_id,
        &fleet.mission,
        fleet.generation,
        "sent_home_by_staff",
    )
    .await
    .map_err(StaffError::Database)?;
    Ok(Done::new(
        json!({"fleetId": fleet_id, "status": fleet.status,
               "failedAttempts": fleet.failed_attempts}),
        json!({"fleetId": fleet_id, "status": "returning"}),
    ))
}

pub(super) async fn refund_order(
    work: &Work<'_>,
    kind: GameplayCompletionKind,
    order_id: i32,
) -> Result<Done, StaffError> {
    let owner: i32 = work
        .transaction
        .query_one(
            "SELECT COALESCE(
                (SELECT user_id FROM research_queue WHERE id = $2 AND $1 = 'research_queue'),
                (SELECT COALESCE(moons.user_id, planets.user_id) FROM construction_queue AS queue
                 LEFT JOIN planets ON planets.id = queue.planet_id
                 LEFT JOIN moons ON moons.id = queue.moon_id
                 WHERE queue.id = $2 AND $1 = 'construction_queue'),
                (SELECT COALESCE(moons.user_id, planets.user_id) FROM shipyard_queue AS queue
                 LEFT JOIN planets ON planets.id = queue.planet_id
                 LEFT JOIN moons ON moons.id = queue.moon_id
                 WHERE queue.id = $2 AND $1 = 'shipyard_queue')) AS owner_id",
            &[&kind.table(), &order_id],
        )
        .await?
        .get::<_, Option<i32>>("owner_id")
        .ok_or(StaffError::NotFound)?;
    let Some([metal, crystal, deuterium]) =
        pay_failed_order(work.transaction, kind, owner, order_id).await?
    else {
        return Err(StaffError::Conflict("nothing_owed"));
    };
    tell_player(
        work.transaction,
        owner,
        "order_refunded",
        "A failed order was refunded",
        &format!("Metal {metal}, crystal {crystal}, deuterium {deuterium}."),
        json!({"metal": metal, "crystal": crystal, "deuterium": deuterium}),
    )
    .await?;
    Ok(Done::new(
        json!({"orderId": order_id, "refund": "owed"}),
        json!({"orderId": order_id, "refund": "paid", "metal": metal, "crystal": crystal,
               "deuterium": deuterium}),
    ))
}

/// The moon has no coordinates of its own and goes along. Debris belongs to the
/// place and stays there.
pub(super) async fn move_planet(
    work: &Work<'_>,
    planet_id: i32,
    (galaxy, system, position): (i32, i32, i32),
) -> Result<Done, StaffError> {
    let transaction = work.transaction;
    // The order of an arrival: fleets and missiles, player, planet.
    transaction
        .query(
            "SELECT id FROM fleets
             WHERE status IN ('outbound', 'holding', 'returning')
               AND (origin_planet_id = $1 OR target_planet_id = $1)
             ORDER BY id FOR UPDATE",
            &[&planet_id],
        )
        .await?;
    transaction
        .query(
            "SELECT id FROM missile_attacks
             WHERE status = 'in_flight' AND (origin_planet_id = $1 OR target_planet_id = $1)
             ORDER BY id FOR UPDATE",
            &[&planet_id],
        )
        .await?;
    let owner: i32 = transaction
        .query_opt("SELECT user_id FROM planets WHERE id = $1", &[&planet_id])
        .await?
        .ok_or(StaffError::NotFound)?
        .get("user_id");
    transaction
        .execute(
            "SELECT id FROM users WHERE id = $1 FOR NO KEY UPDATE",
            &[&owner],
        )
        .await?;
    // From here nobody can launch to or from it, because a launch locks it too.
    lock_planet(transaction, owner, planet_id, None).await?;
    let row = transaction
        .query_one(
            "SELECT universe_id, galaxy, system, position,
                    EXISTS (SELECT 1 FROM fleets
                            WHERE status IN ('outbound', 'holding', 'returning')
                              AND (origin_planet_id = $1 OR target_planet_id = $1))
                    OR EXISTS (SELECT 1 FROM missile_attacks
                               WHERE status = 'in_flight'
                                 AND (origin_planet_id = $1 OR target_planet_id = $1)) AS busy
             FROM planets WHERE id = $1",
            &[&planet_id],
        )
        .await?;
    if row.get("busy") {
        return Err(StaffError::Conflict("fleets_under_way"));
    }
    let bounds = load_balance_settings(&**transaction)
        .await
        .map_err(|error| StaffError::Database(error.to_string()))?
        .fleet;
    if !(1..=bounds.max_galaxies).contains(&galaxy)
        || !(1..=bounds.max_systems).contains(&system)
        || !(1..=bounds.max_positions).contains(&position)
    {
        return Err(StaffError::Invalid("position"));
    }
    let from: (i32, i32, i32) = (row.get("galaxy"), row.get("system"), row.get("position"));
    if from == (galaxy, system, position) {
        return Err(StaffError::Conflict("no_change"));
    }
    transaction
        .execute(
            "UPDATE planets SET galaxy = $2, system = $3, position = $4 WHERE id = $1",
            &[&planet_id, &galaxy, &system, &position],
        )
        .await
        .map_err(|error| match error.code() {
            Some(&SqlState::UNIQUE_VIOLATION) => StaffError::Conflict("position_taken"),
            Some(&SqlState::CHECK_VIOLATION) => StaffError::Invalid("position"),
            _ => error.into(),
        })?;
    let place = |(galaxy, system, position): (i32, i32, i32)| json!({"planetId": planet_id, "galaxy": galaxy, "system": system, "position": position});
    tell_player(
        transaction,
        owner,
        "planet_moved",
        "Your planet was moved",
        &format!(
            "From {}:{}:{} to {galaxy}:{system}:{position}. Reason: {}",
            from.0, from.1, from.2, work.reason
        ),
        json!({"from": place(from), "to": place((galaxy, system, position)),
               "reason": work.reason}),
    )
    .await?;
    Ok(Done::new(place(from), place((galaxy, system, position))))
}
