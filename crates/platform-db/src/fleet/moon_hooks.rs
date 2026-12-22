//! What happens to a moon outside the battle itself: its end, and the limit on
//! attacks at it.

use game_fleet::FleetMissionType;
use tokio_postgres::Transaction;

use super::types::{db_error_text, map_fleet_db_error, FleetWriteError, LocationState, SHIP_TYPES};
use super::types::{DEFENSE_TYPES, SOLAR_SATELLITE};
use crate::{
    drop_site_orders, load_balance_settings, moon_buildings, spent_on_buildings, DbResult, Site,
};

/// MOO-038: one destroy mission of a player at the same moon in the pause. The
/// launch counts, so a recall does not end the wait. A refused launch leaves no
/// fleet behind and does not count.
///
/// The caller holds the player's row, which makes two launches of one player
/// wait for each other.
pub(crate) async fn ensure_destroy_pause(
    transaction: &Transaction<'_>,
    user_id: i32,
    mission_type: FleetMissionType,
    target: Option<&LocationState>,
) -> Result<(), FleetWriteError> {
    let (FleetMissionType::Destroy, Some(moon_id)) =
        (mission_type, target.and_then(|target| target.moon_id))
    else {
        return Ok(());
    };
    let pause = load_balance_settings(transaction)
        .await
        .map_err(|error| FleetWriteError::Database(error.to_string()))?
        .moon_limits
        .destroy_launch_pause_seconds;
    let wait = transaction
        .query_one(
            "SELECT CEIL(EXTRACT(EPOCH FROM
                        MAX(departed_at) + $3::BIGINT * INTERVAL '1 second'
                        - clock_timestamp()))::BIGINT AS seconds
             FROM fleets
             WHERE user_id = $1 AND target_moon_id = $2 AND mission_type = 'destroy'",
            &[&user_id, &moon_id, &pause],
        )
        .await
        .map_err(map_fleet_db_error)?
        .get::<_, Option<i64>>("seconds");
    match wait {
        // Launch times are whole seconds and can be a moment ahead.
        Some(seconds) if pause > 0 && seconds > 0 => Err(FleetWriteError::Invalid(format!(
            "you can send the next destroy mission to this moon in {} seconds",
            seconds.min(pause)
        ))),
        _ => Ok(()),
    }
}

/// End a moon: its stock, units, buildings and orders are lost (MOO-044). The
/// planet is untouched. Returns what its buildings had cost, for the score of
/// the owner; the caller deals with the units.
///
/// The caller holds the moon.
pub(crate) async fn raze_moon(transaction: &Transaction<'_>, moon_id: i32) -> DbResult<i128> {
    let site = Site::Moon(moon_id);
    let spent = spent_on_buildings(transaction, site)
        .await
        .map_err(|error| format!("buildings of the moon: {error:?}"))?;
    drop_site_orders(transaction, site, "the moon was destroyed")
        .await
        .map_err(|error| format!("orders of the moon: {error:?}"))?;
    let cleared = SHIP_TYPES
        .iter()
        .chain(DEFENSE_TYPES.iter())
        .chain([&SOLAR_SATELLITE])
        .copied()
        .chain(moon_buildings().filter_map(|building| building.column(site.location())))
        .map(|column| format!("{column} = 0"))
        .collect::<Vec<_>>()
        .join(", ");
    let destroyed = transaction
        .execute(
            &format!(
                "UPDATE moons SET destroyed_at = clock_timestamp(), metal = 0, crystal = 0,
                                  deuterium = 0, {cleared}
                 WHERE id = $1 AND destroyed_at IS NULL"
            ),
            &[&moon_id],
        )
        .await
        .map_err(db_error_text)?;
    if destroyed == 1 {
        Ok(spent)
    } else {
        Err("target moon disappeared during resolution".to_string())
    }
}
