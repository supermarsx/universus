//! What comes back: unsubscribing, bounces, complaints and STOP; and what staff
//! can do about failed messages.

use platform_auth::Permission;
use serde_json::json;

use super::delivery::destination_hmac;
use super::phone::withdraw_consent;
use super::{
    database_error, CommunicationChannel, CommunicationError, CommunicationEvidenceKey, SmsSettings,
};
use crate::{
    older_than, Database, StaffAction, StaffActionSpec, StaffActor, StaffError, StaffScope,
    StaffTarget,
};

#[derive(Debug, Clone, Default)]
pub struct DeadCommunicationFilter {
    pub channel: Option<CommunicationChannel>,
    /// Continue after this message.
    pub before_id: Option<i64>,
    pub limit: i64,
}

/// A message that failed for good, without its text and without any form of the
/// address (DLV-009).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeadCommunication {
    pub id: i64,
    pub universe_id: i64,
    pub user_id: Option<i32>,
    pub channel: String,
    pub category: String,
    pub template: String,
    pub attempts: i32,
    pub failure: Option<String>,
    pub created_at_unix: i64,
    pub failed_at_unix: Option<i64>,
    pub requeued_before: bool,
    /// Too old to be worth sending.
    pub expired: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeliveryReport {
    /// The address does not exist or refuses mail for good.
    Bounce,
    /// The receiver marked a message as spam.
    Complaint,
    /// The receiver answered STOP.
    Stop,
}

impl DeliveryReport {
    fn as_str(self) -> &'static str {
        match self {
            Self::Bounce => "bounce",
            Self::Complaint => "complaint",
            Self::Stop => "stop",
        }
    }
}

/// How a report names its receiver.
#[derive(Clone, Copy)]
pub enum ReportedReceiver<'a> {
    Address(&'a str),
    ProviderMessage(&'a str),
}

impl Database {
    /// Ends game notices on the channel of a message. The caller has checked the
    /// token of the link. `false` if the message does not exist or is one that
    /// cannot be switched off, such as a security message.
    pub async fn unsubscribe_from_message(
        &self,
        outbox_id: i64,
    ) -> Result<bool, CommunicationError> {
        let mut client = self.pool.get().await.map_err(database_error)?;
        let transaction = client.transaction().await.map_err(database_error)?;
        let message = transaction
            .query_opt(
                "SELECT user_id, channel FROM communication_outbox
                 WHERE id = $1 AND category = 'gameplay_digest'",
                &[&outbox_id],
            )
            .await
            .map_err(database_error)?;
        let Some(message) = message else {
            return Ok(false);
        };
        let channel = CommunicationChannel::parse(message.get("channel"))?;
        withdraw_consent(&transaction, message.get("user_id"), channel).await?;
        transaction.commit().await.map_err(database_error)?;
        Ok(true)
    }

    /// Records a report from the provider. Reporting twice changes nothing.
    pub async fn record_delivery_report(
        &self,
        channel: CommunicationChannel,
        report: DeliveryReport,
        receiver: ReportedReceiver<'_>,
        key: &CommunicationEvidenceKey,
    ) -> Result<bool, CommunicationError> {
        let mut client = self.pool.get().await.map_err(database_error)?;
        let transaction = client.transaction().await.map_err(database_error)?;
        let digest: Option<Vec<u8>> = match receiver {
            ReportedReceiver::Address(address) => Some(destination_hmac(key, address).to_vec()),
            ReportedReceiver::ProviderMessage(message_id) => transaction
                .query_opt(
                    "SELECT destination_hmac FROM communication_outbox
                     WHERE channel = $1 AND provider_message_hmac = $2",
                    &[
                        &channel.as_str(),
                        &&key.evidence_hmac("communication.provider_receipt", message_id)[..],
                    ],
                )
                .await
                .map_err(database_error)?
                .and_then(|row| row.get("destination_hmac")),
        };
        let Some(digest) = digest else {
            return Ok(false);
        };
        // A bounce is worse than a complaint and replaces it.
        transaction
            .execute(
                "INSERT INTO communication_blocks AS current (channel, address_hmac, reason)
                 VALUES ($1, $2, $3)
                 ON CONFLICT (channel, address_hmac) DO UPDATE SET reason = EXCLUDED.reason
                 WHERE current.reason = 'complaint'",
                &[&channel.as_str(), &digest, &report.as_str()],
            )
            .await
            .map_err(database_error)?;
        if let (DeliveryReport::Stop, ReportedReceiver::Address(number)) = (report, receiver) {
            let owners = transaction
                .query(
                    "SELECT id FROM users WHERE phone_number = $1 ORDER BY id",
                    &[&number.trim()],
                )
                .await
                .map_err(database_error)?;
            for owner in owners {
                withdraw_consent(&transaction, owner.get("id"), channel).await?;
            }
        }
        transaction.commit().await.map_err(database_error)?;
        Ok(true)
    }

    /// The receiver answered START. Consent stays withdrawn until the player
    /// gives it again on the site.
    pub async fn lift_sms_stop(
        &self,
        number: &str,
        key: &CommunicationEvidenceKey,
    ) -> Result<(), CommunicationError> {
        let client = self.pool.get().await.map_err(database_error)?;
        client
            .execute(
                "DELETE FROM communication_blocks
                 WHERE channel = 'sms' AND address_hmac = $1 AND reason = 'stop'",
                &[&&destination_hmac(key, number)[..]],
            )
            .await
            .map_err(database_error)?;
        Ok(())
    }

    /// The language of the player's emails and SMS, if one is saved.
    pub async fn account_language(
        &self,
        user_id: i32,
    ) -> Result<Option<String>, CommunicationError> {
        let client = self.pool.get().await.map_err(database_error)?;
        client
            .query_opt("SELECT language FROM users WHERE id = $1", &[&user_id])
            .await
            .map_err(database_error)?
            .map(|row| row.get("language"))
            .ok_or(CommunicationError::NotFound)
    }

    /// The language for emails and SMS. The caller checks that it is offered.
    pub async fn set_account_language(
        &self,
        user_id: i32,
        language: &str,
    ) -> Result<(), CommunicationError> {
        let client = self.pool.get().await.map_err(database_error)?;
        client
            .execute(
                "UPDATE users SET language = $2
                 WHERE id = $1 AND language IS DISTINCT FROM $2",
                &[&user_id, &language],
            )
            .await
            .map_err(database_error)?;
        Ok(())
    }

    /// Newest first, and only of the universes in `scope`.
    pub async fn dead_communications(
        &self,
        scope: &StaffScope,
        filter: &DeadCommunicationFilter,
    ) -> Result<Vec<DeadCommunication>, StaffError> {
        if !(1..=100).contains(&filter.limit) {
            return Err(StaffError::Invalid("limit"));
        }
        let universes = match scope {
            StaffScope::Everywhere => None,
            StaffScope::Universes(ids) => Some(ids.clone()),
        };
        let client = self.staff_connection().await?;
        let rows = client
            .query(
                &format!(
                    "SELECT id, universe_id, user_id, channel, category, template_key, attempts,
                            last_reason_code, requeued_at IS NOT NULL AS requeued,
                            EXTRACT(EPOCH FROM created_at)::BIGINT AS created_at_unix,
                            EXTRACT(EPOCH FROM terminal_at)::BIGINT AS failed_at_unix,
                            COALESCE(expires_at, created_at + interval '72 hours') <= now()
                                AS expired
                     FROM communication_outbox
                     WHERE state = 'dead'
                       AND ($1::BIGINT[] IS NULL OR universe_id = ANY($1))
                       AND ($2::TEXT IS NULL OR channel = $2)
                       AND {}
                     ORDER BY created_at DESC, id DESC LIMIT $4",
                    older_than("communication_outbox", "", "created_at", "$3::BIGINT")
                ),
                &[
                    &universes,
                    &filter.channel.map(CommunicationChannel::as_str),
                    &filter.before_id,
                    &filter.limit,
                ],
            )
            .await?;
        Ok(rows
            .iter()
            .map(|row| DeadCommunication {
                id: row.get("id"),
                universe_id: row.get("universe_id"),
                user_id: row.get("user_id"),
                channel: row.get("channel"),
                category: row.get("category"),
                template: row.get("template_key"),
                attempts: row.get("attempts"),
                failure: row.get("last_reason_code"),
                created_at_unix: row.get("created_at_unix"),
                failed_at_unix: row.get("failed_at_unix"),
                requeued_before: row.get("requeued"),
                expired: row.get("expired"),
            })
            .collect())
    }

    /// Queues a dead message again, once (DLV-009).
    pub async fn requeue_dead_communication(
        &self,
        actor: &StaffActor,
        universe_id: i64,
        outbox_id: i64,
        reason: &str,
        key: &CommunicationEvidenceKey,
    ) -> Result<(), StaffError> {
        let mut client = self.staff_connection().await?;
        let action = StaffAction::begin(
            &mut client,
            actor,
            StaffActionSpec {
                name: "communication.requeue",
                permission: Permission::MonitoringWrite,
                destructive: true,
                target: StaffTarget::in_universe(universe_id, "message", outbox_id, None),
                reason: Some(reason.to_string()),
            },
        )
        .await?;
        if reason.trim().is_empty() {
            return Err(action.refuse(StaffError::Invalid("reason_required")).await);
        }
        let found = action
            .transaction()
            .query_opt(
                "SELECT state, requeued_at IS NOT NULL AS requeued, last_reason_code,
                        COALESCE(expires_at, created_at + interval '72 hours') <= now()
                        OR EXISTS (SELECT 1 FROM auth_action_tokens AS link
                                   WHERE 'security_event:' || link.event_id
                                         = communication_outbox.payload_identity
                                     AND (link.consumed_at IS NOT NULL
                                          OR link.revoked_at IS NOT NULL
                                          OR link.expires_at <= now())) AS expired
                 FROM communication_outbox WHERE id = $1 AND universe_id = $2 FOR UPDATE",
                &[&outbox_id, &universe_id],
            )
            .await?;
        let refusal = match &found {
            None => Some(StaffError::NotFound),
            Some(row) if row.get::<_, String>("state") != "dead" => {
                Some(StaffError::Conflict("message_not_dead"))
            }
            Some(row) if row.get("requeued") => {
                Some(StaffError::Conflict("message_requeued_before"))
            }
            Some(row) if row.get("expired") => Some(StaffError::Conflict("message_expired")),
            Some(_) => None,
        };
        if let Some(refusal) = refusal {
            return Err(action.refuse(refusal).await);
        }
        let previous: Option<String> = found.and_then(|row| row.get("last_reason_code"));
        action
            .transaction()
            .execute(
                "WITH queued AS (
                    UPDATE communication_outbox
                    SET state = 'pending', terminal_at = NULL, available_at = now(),
                        requeued_at = now(), updated_at = now(), last_reason_code = NULL,
                        max_attempts = LEAST(attempts + max_attempts, 20)
                    WHERE id = $1
                    RETURNING id, universe_id, channel, category, state, attempts
                 )
                 INSERT INTO communication_outbox_events (
                    outbox_id, universe_id, channel, category, event_type, state, attempt,
                    actor_subject_hmac
                 ) SELECT id, universe_id, channel, category, 'requeued', state, attempts, $2
                   FROM queued",
                &[
                    &outbox_id,
                    &&key.evidence_hmac(
                        "communication.actor",
                        &format!("staff:{}", actor.user_id().unwrap_or_default()),
                    )[..],
                ],
            )
            .await?;
        action
            .finish(
                Some(json!({"state": "dead", "reason": previous})),
                Some(json!({"state": "pending"})),
            )
            .await
    }

    /// Switches SMS on or off and sets its limits.
    pub async fn set_sms_settings(
        &self,
        actor: &StaffActor,
        settings: &SmsSettings,
        reason: &str,
    ) -> Result<(), StaffError> {
        let before = self
            .sms_settings()
            .await
            .map_err(|error| StaffError::Database(error.to_string()))?;
        let mut client = self.staff_connection().await?;
        let action = StaffAction::begin(
            &mut client,
            actor,
            StaffActionSpec {
                name: "communication.sms_settings",
                permission: Permission::SmsWrite,
                destructive: true,
                target: StaffTarget::platform("setting", "sms"),
                reason: Some(reason.to_string()),
            },
        )
        .await?;
        let prefixes_valid = settings.allowed_prefixes.len() <= 250
            && settings.allowed_prefixes.iter().all(|prefix| {
                prefix.strip_prefix('+').is_some_and(|digits| {
                    (1..=7).contains(&digits.len())
                        && !digits.starts_with('0')
                        && digits.bytes().all(|digit| digit.is_ascii_digit())
                })
            });
        let amounts_valid = settings.part_price_micros > 0
            && [
                settings.player_daily_micros,
                settings.player_monthly_micros,
                settings.total_daily_micros,
                settings.total_monthly_micros,
            ]
            .iter()
            .all(|amount| (0..=1_000_000_000_000).contains(amount));
        if !prefixes_valid || !amounts_valid || settings.part_price_micros > 100_000_000 {
            return Err(action.refuse(StaffError::Invalid("settings_invalid")).await);
        }
        action
            .transaction()
            .execute(
                "UPDATE communication_sms_settings
                 SET enabled = $1, part_price_micros = $2, player_daily_micros = $3,
                     player_monthly_micros = $4, total_daily_micros = $5,
                     total_monthly_micros = $6, allowed_prefixes = $7, updated_at = now()",
                &[
                    &settings.enabled,
                    &settings.part_price_micros,
                    &settings.player_daily_micros,
                    &settings.player_monthly_micros,
                    &settings.total_daily_micros,
                    &settings.total_monthly_micros,
                    &settings.allowed_prefixes,
                ],
            )
            .await?;
        action
            .finish(Some(settings_json(&before)), Some(settings_json(settings)))
            .await
    }

    /// Lets messages go to a player's address again after a bounce or a
    /// complaint. STOP can only be undone by the receiver.
    pub async fn clear_email_block(
        &self,
        actor: &StaffActor,
        universe_id: i64,
        user_id: i32,
        reason: &str,
        key: &CommunicationEvidenceKey,
    ) -> Result<(), StaffError> {
        let mut client = self.staff_connection().await?;
        let action = StaffAction::begin(
            &mut client,
            actor,
            StaffActionSpec {
                name: "communication.unblock_email",
                permission: Permission::UserAssist,
                destructive: false,
                target: StaffTarget::player(universe_id, user_id),
                reason: Some(reason.to_string()),
            },
        )
        .await?;
        let email = action
            .transaction()
            .query_opt(
                "SELECT email FROM users WHERE id = $1 AND universe_id = $2",
                &[&user_id, &universe_id],
            )
            .await?
            .and_then(|row| row.get::<_, Option<String>>("email"))
            .unwrap_or_default();
        let removed = action
            .transaction()
            .query_opt(
                "DELETE FROM communication_blocks
                 WHERE channel = 'email' AND address_hmac = $1 RETURNING reason",
                &[&&destination_hmac(key, &email)[..]],
            )
            .await?;
        let Some(removed) = removed else {
            return Err(action.refuse(StaffError::NotFound).await);
        };
        action
            .finish(
                Some(json!({"blocked": removed.get::<_, String>("reason")})),
                Some(json!({"blocked": null})),
            )
            .await
    }
}

fn settings_json(settings: &SmsSettings) -> serde_json::Value {
    json!({
        "enabled": settings.enabled,
        "partPriceMicros": settings.part_price_micros,
        "playerDailyMicros": settings.player_daily_micros,
        "playerMonthlyMicros": settings.player_monthly_micros,
        "totalDailyMicros": settings.total_daily_micros,
        "totalMonthlyMicros": settings.total_monthly_micros,
        "allowedPrefixes": settings.allowed_prefixes,
    })
}
