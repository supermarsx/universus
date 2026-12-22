//! Mission timeline events and player notifications.

use tokio_postgres::types::Json;
use tokio_postgres::Transaction;

use super::types::{map_fleet_db_error, FleetWriteError};
use crate::{notify, NotificationInput, NotifyError};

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

/// What a notification is about: the kind of row and its id.
pub(crate) enum NoticeSubject {
    Fleet(i32),
    CombatReport(i32),
    EspionageReport(i32),
}

pub(crate) struct Notice<'a> {
    pub(crate) user_id: i32,
    /// A `type_name` of `notification_types`.
    pub(crate) kind: &'a str,
    pub(crate) title: &'a str,
    pub(crate) message: &'a str,
    pub(crate) priority: i32,
    pub(crate) subject: NoticeSubject,
    /// Facts for a translated text. The receiver can read all of it, so it must
    /// hold nothing the receiver may not know.
    pub(crate) metadata: serde_json::Value,
}

/// The only place where fleets create notifications. A notification the player
/// has switched off is not an error.
pub(crate) async fn notify_player(
    transaction: &Transaction<'_>,
    notice: Notice<'_>,
) -> Result<(), FleetWriteError> {
    let reference = match notice.subject {
        NoticeSubject::Fleet(id) => ("fleet", id),
        NoticeSubject::CombatReport(id) => ("combat_report", id),
        NoticeSubject::EspionageReport(id) => ("espionage_report", id),
    };
    notify(
        transaction,
        &NotificationInput {
            priority: Some(notice.priority),
            reference: Some(reference),
            metadata: Some(notice.metadata),
            ..NotificationInput::new(notice.user_id, notice.kind, notice.title, notice.message)
        },
    )
    .await
    .map(|_| ())
    .map_err(|error| match error {
        NotifyError::Database(error) => map_fleet_db_error(error),
        other => FleetWriteError::Database(other.to_string()),
    })
}
