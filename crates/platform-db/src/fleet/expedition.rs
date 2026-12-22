//! Expedition arrivals.

use tokio_postgres::Transaction;

use super::types::{derive_phase_seed, ArrivalDisposition, ClaimedMission};
use crate::DbResult;

pub(crate) async fn resolve_expedition(
    transaction: &Transaction<'_>,
    mission: &ClaimedMission,
) -> DbResult<ArrivalDisposition> {
    let seed = derive_phase_seed(mission, b"expedition");
    let roll = seed[0] % 100;
    let mut result = serde_json::json!({"mission": "expedition", "outcome": "empty"});
    if (45..75).contains(&roll) {
        let occupied = mission.cargo_metal + mission.cargo_crystal + mission.cargo_deuterium;
        let free = mission.cargo_capacity.saturating_sub(occupied);
        let found = (i64::from(u16::from_le_bytes([seed[1], seed[2]])) * 10)
            .min(free)
            .max(0);
        transaction
            .execute(
                "UPDATE fleets SET cargo_metal = cargo_metal + $2 WHERE id = $1",
                &[&mission.id, &found],
            )
            .await
            .map_err(|error| error.to_string())?;
        result =
            serde_json::json!({"mission": "expedition", "outcome": "resources", "metal": found});
    } else if (75..90).contains(&roll) {
        let dark_matter = i32::from(seed[1]).max(1);
        transaction
            .execute(
                "UPDATE users SET dark_matter = dark_matter + $2
                 WHERE universe_id = $1 AND id = $3",
                &[&mission.universe_id, &dark_matter, &mission.user_id],
            )
            .await
            .map_err(|error| error.to_string())?;
        result = serde_json::json!({"mission": "expedition", "outcome": "dark_matter", "amount": dark_matter});
    } else if roll >= 90 {
        if let Some((ship_type, count)) = mission.ships.iter().find(|(_, count)| **count > 0) {
            let lost = (*count / 4).max(1);
            transaction
                .execute(
                    "UPDATE fleet_mission_ships SET current_count = current_count - $3
                     WHERE fleet_id = $1 AND ship_type = $2 AND current_count >= $3",
                    &[&mission.id, ship_type, &lost],
                )
                .await
                .map_err(|error| error.to_string())?;
            result = serde_json::json!({"mission": "expedition", "outcome": "damage", "shipType": ship_type, "lost": lost});
        }
    }
    Ok(ArrivalDisposition::Returning(result))
}
