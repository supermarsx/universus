//! Mission timeline events and player notifications.

use tokio_postgres::types::Json;
use tokio_postgres::Transaction;

use super::types::{map_fleet_db_error, FleetWriteError};

#[allow(clippy::too_many_arguments)]
pub(crate) async fn append_fleet_event(
    transaction: &Transaction<'_>,
    universe_id: i64,
    fleet_id: i32,
    event_key: &str,
    event_type: &str,
    phase_generation: i32,
    actor_user_id: Option<i32>,
    payload: serde_json::Value,
) -> Result<(), FleetWriteError> {
    let inserted = transaction
        .execute(
            "INSERT INTO fleet_mission_events
                (universe_id, fleet_id, sequence, event_key, event_type,
                 phase_generation, actor_user_id, payload)
             SELECT $1, $2, COALESCE(MAX(sequence), 0) + 1, $3, $4, $5, $6, $7
             FROM fleet_mission_events
             WHERE fleet_id = $2
             ON CONFLICT (fleet_id, event_key) DO NOTHING",
            &[
                &universe_id,
                &fleet_id,
                &event_key,
                &event_type,
                &phase_generation,
                &actor_user_id,
                &Json(&payload),
            ],
        )
        .await
        .map_err(map_fleet_db_error)?;
    if inserted == 0 {
        return Err(FleetWriteError::Invalid(format!(
            "fleet event key already exists: {event_key}"
        )));
    }
    Ok(())
}

pub(crate) async fn insert_notification(
    transaction: &Transaction<'_>,
    user_id: i32,
    notification_type: &str,
    title: &str,
    message: &str,
    priority: i32,
    fleet_id: i32,
) -> Result<(), FleetWriteError> {
    transaction
        .execute(
            "INSERT INTO notifications
                (user_id, notification_type_id, title, message, priority,
                 reference_type, reference_id, metadata)
             SELECT $1, id, $3, $4, $5, 'fleet', $6,
                    jsonb_build_object('fleetId', $6)
             FROM notification_types WHERE type_name = $2",
            &[
                &user_id,
                &notification_type,
                &title,
                &message,
                &priority,
                &fleet_id,
            ],
        )
        .await
        .map_err(map_fleet_db_error)?;
    Ok(())
}
