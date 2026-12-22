//! Colonization arrivals (FLT-020).

use tokio_postgres::Transaction;

use super::arrival::set_fleet_cargo;
use super::launch::planet_limit;
use super::notices::notify_fleet_owner;
use super::types::{db_error_text, ArrivalDisposition, ClaimedMission};
use crate::DbResult;

const COLONY_SHIP: &str = "colony_ship";

/// The caller holds the lock on the player, so of several fleets that arrive
/// together each sees the colonies of the ones before it.
pub(crate) async fn resolve_colonization(
    transaction: &Transaction<'_>,
    mission: &ClaimedMission,
) -> DbResult<ArrivalDisposition> {
    if mission.ships.get(COLONY_SHIP).copied().unwrap_or(0) < 1 {
        return Err("colonization fleet has no colony ship at resolution".to_string());
    }
    let row = transaction
        .query_one(
            "SELECT (SELECT COUNT(*) FROM planets
                     WHERE universe_id = $1 AND user_id = $2)::BIGINT AS planets,
                    COALESCE((SELECT astrophysics FROM research
                              WHERE user_id = $2), 0) AS astrophysics,
                    map_place_allowed($3, $4, $5) AS on_map",
            &[
                &mission.universe_id,
                &mission.user_id,
                &mission.target_galaxy,
                &mission.target_system,
                &mission.target_position,
            ],
        )
        .await
        .map_err(db_error_text)?;
    if !row.get::<_, bool>("on_map") {
        return refuse(
            transaction,
            mission,
            "outside_map",
            "The position is outside the known universe. Your fleet is returning.",
        )
        .await;
    }
    if row.get::<_, i64>("planets") >= planet_limit(row.get("astrophysics")) {
        return refuse(
            transaction,
            mission,
            "planet_limit",
            "You cannot own more planets yet. Your fleet is returning.",
        )
        .await;
    }
    let created = transaction
        .query_opt(
            "INSERT INTO planets
                (user_id, name, galaxy, system, position, universe_id,
                 metal, crystal, deuterium)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)
             ON CONFLICT (universe_id, galaxy, system, position) DO NOTHING
             RETURNING id",
            &[
                &mission.user_id,
                &format!(
                    "Colony {}:{}:{}",
                    mission.target_galaxy, mission.target_system, mission.target_position
                ),
                &mission.target_galaxy,
                &mission.target_system,
                &mission.target_position,
                &mission.universe_id,
                &mission.cargo_metal,
                &mission.cargo_crystal,
                &mission.cargo_deuterium,
            ],
        )
        .await
        .map_err(db_error_text)?;
    let Some(created) = created else {
        return refuse(
            transaction,
            mission,
            "position_taken",
            "The position is already settled. Your fleet is returning.",
        )
        .await;
    };
    let planet_id = created.get::<_, i32>("id");
    transaction
        .execute(
            "UPDATE fleet_mission_ships SET current_count = current_count - 1
             WHERE fleet_id = $1 AND ship_type = $2",
            &[&mission.id, &COLONY_SHIP],
        )
        .await
        .map_err(db_error_text)?;
    set_fleet_cargo(transaction, mission.id, [0, 0, 0]).await?;
    notify_fleet_owner(
        transaction,
        mission,
        "Colony founded",
        "Your colony ship has founded a new colony.",
        "colony_founded",
        serde_json::json!({"planetId": planet_id}),
    )
    .await?;
    let result = serde_json::json!({
        "mission": "colonize",
        "colonized": true,
        "planetId": planet_id
    });
    // One colony ship is used up; if it flew alone, nothing is left to return.
    Ok(if mission.ships.values().sum::<i64>() > 1 {
        ArrivalDisposition::Returning(result)
    } else {
        ArrivalDisposition::Completed(result)
    })
}

async fn refuse(
    transaction: &Transaction<'_>,
    mission: &ClaimedMission,
    reason: &str,
    message: &str,
) -> DbResult<ArrivalDisposition> {
    notify_fleet_owner(
        transaction,
        mission,
        "Colony not founded",
        message,
        "colony_refused",
        serde_json::json!({"reason": reason}),
    )
    .await?;
    Ok(ArrivalDisposition::Returning(serde_json::json!({
        "mission": "colonize",
        "colonized": false,
        "reason": reason
    })))
}
