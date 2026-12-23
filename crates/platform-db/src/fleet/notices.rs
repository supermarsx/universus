//! Mission timeline events and player notifications.

use tokio_postgres::types::Json;

use game_fleet::Coordinates;

use super::types::{
    db_error_text, map_fleet_db_error, mission_target_json, position_json, ClaimedMission,
    FleetWriteError,
};
use crate::cached::{Cached, Transaction};
use crate::{notify, DbResult, NotificationInput, NotifyError};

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
    JointAttack(i32),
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
        NoticeSubject::JointAttack(id) => ("acs_group", id),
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

/// Like [`notify_player`], for what must stand even if nobody can be told of it.
/// A failure is logged and undone alone.
pub(crate) async fn try_notify_player(
    transaction: &Transaction<'_>,
    notice: Notice<'_>,
) -> DbResult<()> {
    let kind = notice.kind;
    transaction
        .batch_execute("SAVEPOINT tell_player")
        .await
        .map_err(db_error_text)?;
    if let Err(error) = notify_player(transaction, notice).await {
        tracing::error!(kind, %error, "a player was not told");
        transaction
            .batch_execute("ROLLBACK TO SAVEPOINT tell_player")
            .await
            .map_err(db_error_text)?;
    }
    transaction
        .batch_execute("RELEASE SAVEPOINT tell_player")
        .await
        .map_err(db_error_text)
}

/// FLT-021: tell the target of an announced attack that it is over without a
/// battle. The reason is not told: it can be a ban or a pact of the attacker.
/// Call it once per attack, with any of its fleets: for a joint attack when its
/// last fleet has turned round. Does nothing for a fleet that announced nothing.
pub(crate) async fn tell_attack_is_over(
    transaction: &Transaction<'_>,
    fleet_id: i32,
) -> DbResult<()> {
    let Some(row) = transaction
        .query_opt(
            "SELECT target_owner_id, origin_kind, origin_galaxy, origin_system, origin_position,
                    target_kind, target_galaxy, target_system, target_position
             FROM fleets
             WHERE id = $1 AND mission_type IN ('attack', 'acs_attack', 'acs_join', 'destroy')
               AND target_owner_id <> user_id",
            &[&fleet_id],
        )
        .await
        .map_err(db_error_text)?
    else {
        return Ok(());
    };
    let place = |side: &str| {
        let number = |part: &str| row.get::<_, i32>(format!("{side}_{part}").as_str());
        position_json(
            row.get(format!("{side}_kind").as_str()),
            &Coordinates::new(number("galaxy"), number("system"), number("position")),
        )
    };
    try_notify_player(
        transaction,
        Notice {
            // Whoever was warned, even if the planet has another owner now.
            user_id: row.get("target_owner_id"),
            kind: "fleet_arrived",
            title: "Attack turned back",
            message: "A hostile fleet that was on its way to you has turned back.",
            priority: 3,
            subject: NoticeSubject::Fleet(fleet_id),
            metadata: serde_json::json!({
                "event": "attack_turned_back",
                "origin": place("origin"),
                "target": place("target")
            }),
        },
    )
    .await
}

/// Tell the owner how a mission went. `facts` is added to the event and target.
pub(crate) async fn notify_fleet_owner(
    transaction: &Transaction<'_>,
    mission: &ClaimedMission,
    title: &str,
    message: &str,
    event: &str,
    facts: serde_json::Value,
) -> DbResult<()> {
    let mut metadata = serde_json::json!({
        "event": event,
        "mission": mission.mission_type.as_str(),
        "target": mission_target_json(mission)
    });
    if let (Some(metadata), serde_json::Value::Object(facts)) = (metadata.as_object_mut(), facts) {
        metadata.extend(facts);
    }
    notify_player(
        transaction,
        Notice {
            user_id: mission.user_id,
            kind: "fleet_arrived",
            title,
            message,
            priority: 2,
            subject: NoticeSubject::Fleet(mission.id),
            metadata,
        },
    )
    .await
    .map_err(|error| error.to_string())
}
