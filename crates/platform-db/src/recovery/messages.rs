//! Mail and text messages. One that may have gone out never goes out again.

use deadpool_postgres::{Client, Transaction};
use serde_json::{json, Value};

use super::{count, Restore};
use crate::DbResult;

const ENDED: &str = "state IN ('sent', 'dead', 'suppressed') AND updated_at >= $1";

pub(super) async fn import(
    transaction: &Transaction<'_>,
    lost: &Client,
    restore: &Restore<'_>,
) -> DbResult<()> {
    let since = restore.restored_to;
    super::import(
        transaction,
        lost,
        "communication_outbox",
        &["*"],
        ENDED,
        since,
    )
    .await
}

pub(super) async fn settle(
    transaction: &Transaction<'_>,
    restore: &Restore<'_>,
) -> DbResult<Value> {
    let mut known = 0;
    if restore.lost.is_some() {
        known = count(
            transaction,
            "messages that ended",
            "UPDATE communication_outbox AS here
             SET state = there.state, attempts = there.attempts, sent_at = there.sent_at,
                 terminal_at = there.terminal_at, provider_key = there.provider_key,
                 provider_message_hmac = there.provider_message_hmac,
                 destination_hmac = there.destination_hmac,
                 destination_masked = there.destination_masked,
                 last_reason_code = there.last_reason_code, lease_owner = NULL,
                 lease_until = NULL, send_started_at = there.send_started_at, updated_at = now()
             FROM lost_communication_outbox AS there
             WHERE here.id = there.id AND here.user_id = there.user_id
               AND here.created_at = there.created_at
               AND here.state IN ('pending', 'leased', 'retry')",
        )
        .await?;
    }
    // Due before the failure: perhaps it was sent in the last moments, which
    // nobody recorded. Staff see it as failed and can queue it again.
    let held = count(
        transaction,
        "messages that may have been sent",
        "WITH held AS (
             UPDATE communication_outbox
             SET state = 'dead', terminal_at = now(), last_reason_code = 'restore_unclear',
                 lease_owner = NULL, lease_until = NULL, updated_at = now()
             WHERE state = 'leased'
                OR (state IN ('pending', 'retry')
                    AND available_at <= (SELECT until FROM restore_window))
             RETURNING id, universe_id, channel, category, attempts)
         INSERT INTO communication_outbox_events (
             outbox_id, universe_id, channel, category, event_type, state, reason_code, attempt,
             actor_subject_hmac)
         SELECT id, universe_id, channel, category, 'dead', 'dead', 'restore_unclear', attempts,
                decode(current_setting('app.communication_actor_subject_hmac'), 'hex')
         FROM held",
    )
    .await?;
    Ok(json!({ "endedBefore": known, "heldBack": held }))
}
