//! Debris harvest arrivals.

use tokio_postgres::Transaction;

use super::types::{ArrivalDisposition, ClaimedMission};
use crate::DbResult;

pub(crate) async fn resolve_harvest(
    transaction: &Transaction<'_>,
    mission: &ClaimedMission,
) -> DbResult<ArrivalDisposition> {
    let row = transaction
        .query_opt(
            "SELECT id, metal, crystal, deuterium FROM debris_fields
             WHERE universe_id = $1 AND galaxy = $2 AND system = $3 AND position = $4
             FOR UPDATE",
            &[
                &mission.universe_id,
                &mission.target_galaxy,
                &mission.target_system,
                &mission.target_position,
            ],
        )
        .await
        .map_err(|error| error.to_string())?;
    let Some(row) = row else {
        return Ok(ArrivalDisposition::Returning(serde_json::json!({
            "mission": "harvest", "collected": {"metal": 0, "crystal": 0, "deuterium": 0}
        })));
    };
    let occupied = mission
        .cargo_metal
        .checked_add(mission.cargo_crystal)
        .and_then(|value| value.checked_add(mission.cargo_deuterium))
        .ok_or_else(|| "fleet cargo overflow".to_string())?;
    let mut free = mission.cargo_capacity.saturating_sub(occupied);
    let take_metal = row.get::<_, i64>("metal").min(free).max(0);
    free -= take_metal;
    let take_crystal = row.get::<_, i64>("crystal").min(free).max(0);
    free -= take_crystal;
    let take_deuterium = row.get::<_, i64>("deuterium").min(free).max(0);
    transaction
        .execute(
            "UPDATE debris_fields
             SET metal = metal - $2, crystal = crystal - $3,
                 deuterium = deuterium - $4, updated_at = clock_timestamp()
             WHERE id = $1",
            &[
                &row.get::<_, i32>("id"),
                &take_metal,
                &take_crystal,
                &take_deuterium,
            ],
        )
        .await
        .map_err(|error| error.to_string())?;
    transaction
        .execute(
            "UPDATE fleets SET cargo_metal = cargo_metal + $2,
                               cargo_crystal = cargo_crystal + $3,
                               cargo_deuterium = cargo_deuterium + $4
             WHERE id = $1",
            &[&mission.id, &take_metal, &take_crystal, &take_deuterium],
        )
        .await
        .map_err(|error| error.to_string())?;
    Ok(ArrivalDisposition::Returning(serde_json::json!({
        "mission": "harvest",
        "collected": {"metal": take_metal, "crystal": take_crystal, "deuterium": take_deuterium}
    })))
}
