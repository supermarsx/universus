//! Espionage arrivals.

use tokio_postgres::Transaction;

use super::arrival::lock_resolution_target;
use super::types::{ArrivalDisposition, ClaimedMission};
use crate::DbResult;

pub(crate) async fn resolve_espionage(
    transaction: &Transaction<'_>,
    mission: &ClaimedMission,
) -> DbResult<ArrivalDisposition> {
    let target = lock_resolution_target(transaction, mission).await?;
    let probes = mission.ships.get("espionage_probe").copied().unwrap_or(0);
    let detail = if probes >= 5 {
        "resources_ships_defenses"
    } else if probes >= 2 {
        "resources_ships"
    } else {
        "resources"
    };
    let ships = (probes >= 2).then_some(&target.ships);
    let defenses = (probes >= 5).then_some(&target.defenses);
    Ok(ArrivalDisposition::Returning(serde_json::json!({
        "mission": "espionage",
        "detail": detail,
        "targetOwnerId": target.owner_id,
        "resources": {
            "metal": target.metal,
            "crystal": target.crystal,
            "deuterium": target.deuterium
        },
        "ships": ships,
        "defenses": defenses
    })))
}
