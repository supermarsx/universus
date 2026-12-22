//! Debris harvest arrivals.

use tokio_postgres::Transaction;

use super::arrival::set_fleet_cargo;
use super::notices::notify_fleet_owner;
use super::types::{db_error_text, hold_of, ArrivalDisposition, ClaimedMission};
use crate::DbResult;

const RECYCLER: &str = "recycler";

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
        .map_err(db_error_text)?;
    let field = row.as_ref().map_or([0; 3], |row| {
        [row.get("metal"), row.get("crystal"), row.get("deuterium")]
    });
    let cargo = [
        mission.cargo_metal,
        mission.cargo_crystal,
        mission.cargo_deuterium,
    ];
    // DEB-003: only recyclers collect, and only into space that is free. What
    // the fleet brought along lies in the holds of the escort first.
    let recyclers = hold_of(
        mission,
        mission.ships.iter().filter(|(ship, _)| *ship == RECYCLER),
    )?;
    let loaded = cargo
        .iter()
        .try_fold(0_i64, |sum, amount| sum.checked_add(*amount))
        .ok_or_else(|| "fleet cargo overflow".to_string())?;
    let mut free = hold_of(mission, &mission.ships)?
        .saturating_sub(loaded)
        .clamp(0, recyclers);
    let taken = field.map(|amount: i64| {
        let part = amount.clamp(0, free);
        free -= part;
        part
    });
    let [metal, crystal, deuterium] = taken;
    if let (Some(row), true) = (&row, taken != [0; 3]) {
        transaction
            .execute(
                "UPDATE debris_fields
                 SET metal = metal - $2, crystal = crystal - $3,
                     deuterium = deuterium - $4, updated_at = clock_timestamp()
                 WHERE id = $1",
                &[&row.get::<_, i32>("id"), &metal, &crystal, &deuterium],
            )
            .await
            .map_err(db_error_text)?;
        set_fleet_cargo(
            transaction,
            mission.id,
            [cargo[0] + metal, cargo[1] + crystal, cargo[2] + deuterium],
        )
        .await?;
    }
    let collected = serde_json::json!({
        "metal": metal, "crystal": crystal, "deuterium": deuterium
    });
    let (title, message, event) = if taken == [0; 3] {
        (
            "No debris found",
            "Your recyclers found nothing to collect and are returning.",
            "harvest_empty",
        )
    } else {
        (
            "Debris collected",
            "Your recyclers have collected debris and are returning.",
            "harvest_collected",
        )
    };
    notify_fleet_owner(
        transaction,
        mission,
        title,
        message,
        event,
        serde_json::json!({"collected": collected}),
    )
    .await?;
    Ok(ArrivalDisposition::Returning(serde_json::json!({
        "mission": "harvest",
        "collected": collected
    })))
}
