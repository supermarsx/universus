//! Colonization arrivals.

use tokio_postgres::Transaction;

use super::types::{ArrivalDisposition, ClaimedMission};
use crate::DbResult;

pub(crate) async fn resolve_colonization(
    transaction: &Transaction<'_>,
    mission: &ClaimedMission,
) -> DbResult<ArrivalDisposition> {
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
        .map_err(|error| error.to_string())?;
    let Some(created) = created else {
        return Ok(ArrivalDisposition::Returning(serde_json::json!({
            "mission": "colonize",
            "colonized": false,
            "reason": "coordinate_occupied_before_arrival"
        })));
    };
    let colony_ship = mission.ships.get("colony_ship").copied().unwrap_or(0);
    if colony_ship < 1 {
        return Err("colonization fleet has no colony ship at resolution".to_string());
    }
    transaction
        .execute(
            "UPDATE fleet_mission_ships SET current_count = current_count - 1
             WHERE fleet_id = $1 AND ship_type = 'colony_ship' AND current_count >= 1",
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
    Ok(ArrivalDisposition::Returning(serde_json::json!({
        "mission": "colonize",
        "colonized": true,
        "planetId": created.get::<_, i32>("id")
    })))
}
