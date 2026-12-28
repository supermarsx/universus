//! What a delivery service does with a leased message.
//!
//! [`prepare_delivery`](Database::prepare_delivery) decides, on the facts of
//! this moment, whether the message may go out and what it says.
//! [`begin_communication_attempt`](Database::begin_communication_attempt) counts
//! the attempt. Only then is the provider called.

use serde_json::Value;
use tokio_postgres::Row;
use zeroize::Zeroizing;

use super::{
    actor_hmac, database_error, ensure_active_job_snapshot, insert_event, map_job,
    mask_destination, validate_reason, validate_tokenish, CommunicationActor,
    CommunicationCategory, CommunicationChannel, CommunicationError, CommunicationEvidenceKey,
    CommunicationJob, CommunicationState, COMMUNICATION_SCOPE_DISPATCH, MAX_LEASE_SECONDS,
};
use crate::Database;

/// From this many notices of one type on, one summary replaces them (NOT-007).
const SUMMARY_FROM: i64 = 10;
const SUMMARY_WINDOW_SECONDS: i64 = 60;
/// A link that dies while the message is on its way is no use either.
const LINK_MARGIN_SECONDS: i64 = 30;

/// What a message says. The words come from the caller's texts.
#[derive(Clone, PartialEq)]
pub enum DeliveryContent {
    /// A link from `auth_action_tokens`; the token is an HMAC of `event_id`.
    Link {
        purpose: String,
        event_id: String,
        expires_at_unix: i64,
    },
    /// A security message without a link, named by its template.
    SecurityNotice {
        template: String,
    },
    /// The time to verify the address runs out.
    VerificationReminder {
        due_at_unix: i64,
    },
    Notice {
        notice_type: String,
        /// Facts of the notification. Names in it were chosen by players.
        facts: Value,
        /// The player's own planet or moon that the facts are about.
        place_name: Option<String>,
    },
    Summary {
        notice_type: String,
        count: i64,
    },
    Withdrawal {
        id: i64,
        order: Option<i64>,
        full_name: String,
        contract: String,
        details: String,
        submitted_at: i64,
    },
    Receipt {
        facts: Value,
    },
    PhoneCode {
        event_id: String,
    },
}

pub struct Delivery {
    pub destination: Zeroizing<String>,
    pub destination_hmac: [u8; 32],
    pub destination_masked: String,
    pub language: Option<String>,
    pub username: String,
    pub content: DeliveryContent,
}

impl std::fmt::Debug for Delivery {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("Delivery([REDACTED])")
    }
}

#[derive(Debug)]
pub enum DeliveryDecision {
    Send(Box<Delivery>),
    Suppress(&'static str),
    Wait { seconds: i64, reason: &'static str },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AttemptStart {
    Started(CommunicationJob),
    /// The reason code of the spending limit that this message would exceed.
    TooExpensive(&'static str),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommunicationChannelStatus {
    pub channel: CommunicationChannel,
    /// `off`, `ready` or `failing`.
    pub state: String,
    pub reason: Option<String>,
    pub provider_key: Option<String>,
    pub last_sent_at_unix: Option<i64>,
    pub updated_at_unix: i64,
    /// The service reported within the last two minutes. If not, it is down.
    pub current: bool,
}

/// The form in which addresses are compared.
pub(super) fn destination_hmac(key: &CommunicationEvidenceKey, destination: &str) -> [u8; 32] {
    key.evidence_hmac(
        "communication.destination",
        &destination.trim().to_lowercase(),
    )
}

impl Database {
    pub async fn prepare_delivery(
        &self,
        job: &CommunicationJob,
        actor: &CommunicationActor,
        evidence_key: &CommunicationEvidenceKey,
    ) -> Result<DeliveryDecision, CommunicationError> {
        actor.require_scope(COMMUNICATION_SCOPE_DISPATCH)?;
        actor.require_universe(job.universe_id)?;
        let client = self.pool.get().await.map_err(database_error)?;
        let worker_id = job
            .lease_owner
            .as_deref()
            .ok_or(CommunicationError::Conflict("communication is not leased"))?;
        ensure_active_job_snapshot(&client, job, worker_id).await?;
        let facts = client
            .query_one(
                "SELECT account.username, account.language, account.email, account.email_verified,
                        account.phone_number, account.phone_verified,
                        unix_seconds(account.verification_due_at) AS verification_due_at,
                        account.privacy_restriction_active OR account.privacy_erasure_pending
                            AS restricted,
                        account.privacy_erased_at IS NOT NULL AS erased,
                        communication_channel_enabled(job.universe_id, job.channel, job.category)
                            AS enabled,
                        COALESCE((SELECT enabled FROM privacy_communication_preferences AS chosen
                                  WHERE chosen.universe_id = job.universe_id
                                    AND chosen.user_id = job.user_id
                                    AND chosen.channel = job.channel
                                    AND chosen.category = 'gameplay_digest'), FALSE) AS consent,
                        COALESCE(job.expires_at, job.created_at + interval '72 hours') <= now()
                            AS expired
                 FROM communication_outbox AS job
                 JOIN users AS account ON account.id = job.user_id
                                      AND account.universe_id = job.universe_id
                 WHERE job.id = $1",
                &[&job.id],
            )
            .await
            .map_err(database_error)?;
        for (refused, reason) in [
            (facts.get("erased"), "privacy_erasure"),
            (!facts.get::<_, bool>("enabled"), "channel_policy_disabled"),
            (facts.get("expired"), "message_expired"),
        ] {
            if refused {
                return Ok(DeliveryDecision::Suppress(reason));
            }
        }

        let event_id = job
            .payload_identity
            .split_once(':')
            .map_or("", |(_, id)| id);
        let account_email = || facts.get::<_, Option<String>>("email").unwrap_or_default();
        let sms = job.channel == CommunicationChannel::Sms;
        let (content, destination) = match job.template_key.as_str() {
            "password_reset"
            | "account_verification"
            | "email_change"
            | "email_change_undo"
            | "email_login"
                if !sms =>
            {
                let link = client
                    .query_opt(
                        "SELECT purpose, target_email,
                                unix_seconds(expires_at) AS expires_at_unix
                         FROM auth_action_tokens
                         WHERE event_id = $1 AND user_id = $2 AND consumed_at IS NULL
                           AND revoked_at IS NULL
                           AND (purpose <> 'email_login' OR EXISTS (
                               SELECT FROM users u WHERE u.id = $2 AND u.email = target_email
                                  AND CASE WHEN staff_binding IS NOT NULL THEN staff_email_login_allowed(u.id)
                                           ELSE u.email_login_enabled AND email_login_allowed(u.id) END))
                           AND expires_at > now() + ($3::BIGINT * interval '1 second')",
                        &[&event_id, &job.user_id, &LINK_MARGIN_SECONDS],
                    )
                    .await
                    .map_err(database_error)?;
                let Some(link) = link else {
                    return Ok(DeliveryDecision::Suppress("link_not_usable"));
                };
                (
                    DeliveryContent::Link {
                        purpose: link.get("purpose"),
                        event_id: event_id.to_string(),
                        expires_at_unix: link.get("expires_at_unix"),
                    },
                    link.get("target_email"),
                )
            }
            "phone_verification" if sms => {
                let request = client
                    .query_opt(
                        "SELECT phone_number FROM communication_phone_verifications
                         WHERE event_id = $1 AND user_id = $2 AND closed_at IS NULL
                           AND expires_at > now() + ($3::BIGINT * interval '1 second')",
                        &[&event_id, &job.user_id, &LINK_MARGIN_SECONDS],
                    )
                    .await
                    .map_err(database_error)?;
                let Some(request) = request else {
                    return Ok(DeliveryDecision::Suppress("code_not_usable"));
                };
                (
                    DeliveryContent::PhoneCode {
                        event_id: event_id.to_string(),
                    },
                    request.get("phone_number"),
                )
            }
            "notice" | "receipt" => {
                let receipt = job.template_key == "receipt" && !sms;
                let notice = client
                    .query_opt(
                        "SELECT types.type_name,
                                COALESCE(entry.metadata, '{}'::JSONB) || jsonb_strip_nulls(
                                    jsonb_build_object('from', (
                                        SELECT sender.username FROM users AS sender
                                        WHERE sender.id::TEXT = entry.metadata ->> 'fromUserId'
                                          AND sender.privacy_erased_at IS NULL))) AS facts,
                                COALESCE(CASE $3
                                    WHEN 'sms' THEN types.sms_allowed AND chosen.sms_enabled
                                    ELSE types.email_allowed AND chosen.email_enabled
                                    END, FALSE) AS wanted,
                                (SELECT place.name FROM planets AS place
                                 WHERE place.user_id = entry.user_id
                                   AND place.galaxy::TEXT = entry.metadata #>> '{target,galaxy}'
                                   AND place.system::TEXT = entry.metadata #>> '{target,system}'
                                   AND place.position::TEXT = entry.metadata #>> '{target,position}'
                                 LIMIT 1) AS place_name
                         FROM notifications AS entry
                         JOIN notification_types AS types ON types.id = entry.notification_type_id
                         LEFT JOIN notification_preferences AS chosen
                           ON chosen.notification_type_id = types.id
                          AND chosen.user_id = entry.user_id
                         WHERE entry.id::TEXT = $1 AND entry.user_id = $2",
                        &[&event_id, &job.user_id, &job.channel.as_str()],
                    )
                    .await
                    .map_err(database_error)?;
                let Some(notice) = notice else {
                    return Ok(DeliveryDecision::Suppress("notification_deleted"));
                };
                if !receipt {
                    let verified = facts.get::<_, bool>(if sms {
                        "phone_verified"
                    } else {
                        "email_verified"
                    });
                    for (refused, reason) in [
                        (facts.get("restricted"), "account_restricted"),
                        (!facts.get::<_, bool>("consent"), "consent_missing"),
                        (!notice.get::<_, bool>("wanted"), "type_switched_off"),
                        (!verified, "contact_not_verified"),
                    ] {
                        if refused {
                            return Ok(DeliveryDecision::Suppress(reason));
                        }
                    }
                }
                let notice_type: String = notice.get("type_name");
                let content = if receipt {
                    DeliveryContent::Receipt {
                        facts: notice.get("facts"),
                    }
                } else {
                    match burst(&client, job, &notice_type).await? {
                        Burst::None => DeliveryContent::Notice {
                            notice_type,
                            facts: notice.get("facts"),
                            place_name: notice.get("place_name"),
                        },
                        Burst::Summary(count) => DeliveryContent::Summary { notice_type, count },
                        Burst::Wait(seconds) => {
                            return Ok(DeliveryDecision::Wait {
                                seconds,
                                reason: "grouping",
                            })
                        }
                    }
                };
                let destination = if sms {
                    facts
                        .get::<_, Option<String>>("phone_number")
                        .unwrap_or_default()
                } else {
                    account_email()
                };
                (content, destination)
            }
            "withdrawal_receipt"
                if !sms && job.category == CommunicationCategory::Transactional =>
            {
                let Ok(id) = event_id.parse::<i64>() else {
                    return Ok(DeliveryDecision::Suppress("receipt_missing"));
                };
                // A later address change cannot redirect a confidential receipt.
                let Some(row)=client.query_opt("SELECT c.full_name,c.order_id,c.contract,c.details,unix_seconds(c.submitted_at)
                    FROM support_cases c JOIN users u ON u.id=c.user_id
                    WHERE c.id=$1 AND c.user_id=$2 AND c.universe_id=$3 AND c.category='withdrawal'
                    AND c.email_queued AND u.email_verified AND lower(c.confirmation_email)=lower(u.email)
                    AND lower(u.email)=lower($4)", &[&id,&job.user_id,&job.universe_id,&account_email()]).await.map_err(database_error)?
                else {return Ok(DeliveryDecision::Suppress("receipt_missing"));};
                (
                    DeliveryContent::Withdrawal {
                        id,
                        full_name: row.get(0),
                        order: row.get(1),
                        contract: row.get(2),
                        details: row.get(3),
                        submitted_at: row.get(4),
                    },
                    account_email(),
                )
            }
            "verification_reminder" if !sms => {
                if facts.get("email_verified") {
                    return Ok(DeliveryDecision::Suppress("already_verified"));
                }
                (
                    DeliveryContent::VerificationReminder {
                        due_at_unix: facts.get("verification_due_at"),
                    },
                    account_email(),
                )
            }
            template if !sms && job.category == CommunicationCategory::Security => (
                DeliveryContent::SecurityNotice {
                    template: template.to_string(),
                },
                account_email(),
            ),
            _ => return Ok(DeliveryDecision::Suppress("template_unsupported")),
        };

        let destination = Zeroizing::new(destination);
        let Ok(destination_masked) = mask_destination(job.channel, &destination) else {
            return Ok(DeliveryDecision::Suppress("contact_missing"));
        };
        let digest = destination_hmac(evidence_key, &destination);
        let blocked = client
            .query_opt(
                "SELECT 1 FROM communication_blocks
                 WHERE channel = $1 AND address_hmac = $2
                   AND (reason <> 'complaint' OR $3 <> 'security')",
                &[&job.channel.as_str(), &&digest[..], &job.category.as_str()],
            )
            .await
            .map_err(database_error)?;
        if blocked.is_some() {
            return Ok(DeliveryDecision::Suppress("address_blocked"));
        }
        Ok(DeliveryDecision::Send(Box::new(Delivery {
            destination,
            destination_hmac: digest,
            destination_masked,
            language: facts.get("language"),
            username: facts.get("username"),
            content,
        })))
    }

    /// Counts the attempt and renews the lease. `parts` is the number of parts
    /// of an SMS, whose cost is reserved at the same time. A summary takes the
    /// place of the other waiting notices of its type.
    #[allow(clippy::too_many_arguments)]
    pub async fn begin_communication_attempt(
        &self,
        job: &CommunicationJob,
        lease_seconds: i64,
        summary_of: Option<&str>,
        parts: Option<i32>,
        actor: &CommunicationActor,
        evidence_key: &CommunicationEvidenceKey,
    ) -> Result<AttemptStart, CommunicationError> {
        actor.require_scope(COMMUNICATION_SCOPE_DISPATCH)?;
        actor.require_universe(job.universe_id)?;
        if !(1..=MAX_LEASE_SECONDS).contains(&lease_seconds) {
            return Err(CommunicationError::InvalidInput(
                "lease duration is invalid",
            ));
        }
        let mut client = self.pool.get().await.map_err(database_error)?;
        let transaction = client.transaction().await.map_err(database_error)?;
        let row = transaction
            .query_opt(
                "UPDATE communication_outbox
                 SET attempts = attempts + 1, send_started_at = now(), updated_at = now(),
                     lease_until = now() + ($3::BIGINT * INTERVAL '1 second')
                 WHERE id = $1 AND state = 'leased' AND lease_owner = $2
                   AND lease_until > now() AND attempts < max_attempts
                   AND send_started_at IS NULL
                 RETURNING id, universe_id, user_id, channel, category, template_key,
                    payload_identity, idempotency_key, state, attempts, max_attempts,
                    lease_owner, EXTRACT(EPOCH FROM lease_until)::BIGINT AS lease_until_unix,
                    EXTRACT(EPOCH FROM created_at)::BIGINT AS created_at_unix",
                &[&job.id, &job.lease_owner, &lease_seconds],
            )
            .await
            .map_err(database_error)?
            .ok_or(CommunicationError::Conflict(
                "communication lease expired or is not owned",
            ))?;
        let started = map_job(&row)?;
        if let Some(parts) = parts {
            if let Some(limit) = super::phone::reserve_cost(&transaction, &started, parts).await? {
                transaction.rollback().await.map_err(database_error)?;
                return Ok(AttemptStart::TooExpensive(limit));
            }
        }
        let actor_digest = actor_hmac(actor, evidence_key);
        insert_event(
            &transaction,
            &started,
            "send_started",
            CommunicationState::Leased,
            None,
            actor_digest,
        )
        .await?;
        if let Some(notice_type) = summary_of {
            let covered = transaction
                .query(
                    "UPDATE communication_outbox
                     SET state = 'suppressed', terminal_at = now(), updated_at = now(),
                         last_reason_code = 'grouped', lease_owner = NULL, lease_until = NULL
                     WHERE id IN (
                        SELECT id FROM communication_outbox
                        WHERE universe_id = $1 AND user_id = $2 AND channel = $3
                          AND notice_type = $4 AND id <> $5
                          AND state IN ('pending', 'retry', 'leased') AND send_started_at IS NULL
                        ORDER BY id FOR UPDATE SKIP LOCKED)
                     RETURNING id, universe_id, user_id, channel, category, template_key,
                        payload_identity, idempotency_key, state, attempts, max_attempts,
                        lease_owner, EXTRACT(EPOCH FROM lease_until)::BIGINT AS lease_until_unix,
                        EXTRACT(EPOCH FROM created_at)::BIGINT AS created_at_unix",
                    &[
                        &job.universe_id,
                        &job.user_id,
                        &job.channel.as_str(),
                        &notice_type,
                        &job.id,
                    ],
                )
                .await
                .map_err(database_error)?;
            for row in &covered {
                insert_event(
                    &transaction,
                    &map_job(row)?,
                    "suppressed",
                    CommunicationState::Suppressed,
                    Some("grouped"),
                    actor_digest,
                )
                .await?;
            }
        }
        transaction.commit().await.map_err(database_error)?;
        Ok(AttemptStart::Started(started))
    }

    /// Ends a message that no further attempt can help.
    pub async fn give_up_communication(
        &self,
        job: &CommunicationJob,
        provider_key: &str,
        reason_code: &str,
        actor: &CommunicationActor,
        evidence_key: &CommunicationEvidenceKey,
    ) -> Result<CommunicationJob, CommunicationError> {
        actor.require_scope(COMMUNICATION_SCOPE_DISPATCH)?;
        actor.require_universe(job.universe_id)?;
        validate_reason(reason_code)?;
        validate_tokenish(provider_key, 2, 64, "provider key is invalid")?;
        let worker_id = job.lease_owner.as_deref().unwrap_or_default();
        self.finish_communication(
            job,
            worker_id,
            CommunicationState::Dead,
            provider_key,
            Some(reason_code),
            None,
            None,
            None,
            actor,
            evidence_key,
        )
        .await
    }

    /// Puts a leased message back without using up an attempt.
    pub async fn defer_communication(
        &self,
        job: &CommunicationJob,
        reason_code: &str,
        seconds: i64,
        actor: &CommunicationActor,
        evidence_key: &CommunicationEvidenceKey,
    ) -> Result<(), CommunicationError> {
        actor.require_scope(COMMUNICATION_SCOPE_DISPATCH)?;
        actor.require_universe(job.universe_id)?;
        validate_reason(reason_code)?;
        let mut client = self.pool.get().await.map_err(database_error)?;
        let transaction = client.transaction().await.map_err(database_error)?;
        let row = transaction
            .query_opt(
                "UPDATE communication_outbox
                 SET state = 'retry', lease_owner = NULL, lease_until = NULL,
                     last_reason_code = $3, updated_at = now(),
                     available_at = now() + (GREATEST($4::BIGINT, 1) * INTERVAL '1 second')
                 WHERE id = $1 AND state = 'leased' AND lease_owner = $2
                   AND send_started_at IS NULL
                 RETURNING id, universe_id, user_id, channel, category, template_key,
                    payload_identity, idempotency_key, state, attempts, max_attempts,
                    lease_owner, EXTRACT(EPOCH FROM lease_until)::BIGINT AS lease_until_unix,
                    EXTRACT(EPOCH FROM created_at)::BIGINT AS created_at_unix",
                &[&job.id, &job.lease_owner, &reason_code, &seconds],
            )
            .await
            .map_err(database_error)?
            .ok_or(CommunicationError::Conflict(
                "communication lease expired or is not owned",
            ))?;
        insert_event(
            &transaction,
            &map_job(&row)?,
            "retry_scheduled",
            CommunicationState::Retry,
            Some(reason_code),
            actor_hmac(actor, evidence_key),
        )
        .await?;
        transaction.commit().await.map_err(database_error)
    }

    /// Ends messages that are too old to be of use. Runs also while a channel
    /// is off, so that switching it on does not send a flood of old messages.
    pub async fn expire_communications(
        &self,
        channel: CommunicationChannel,
        actor: &CommunicationActor,
        evidence_key: &CommunicationEvidenceKey,
    ) -> Result<u64, CommunicationError> {
        actor.require_scope(COMMUNICATION_SCOPE_DISPATCH)?;
        actor.require_global()?;
        let client = self.pool.get().await.map_err(database_error)?;
        let expired = client
            .execute(
                "WITH expired AS (
                    UPDATE communication_outbox
                    SET state = 'suppressed', terminal_at = now(), updated_at = now(),
                        last_reason_code = 'message_expired'
                    WHERE id IN (
                        SELECT id FROM communication_outbox
                        WHERE channel = $1 AND state IN ('pending', 'retry')
                          AND COALESCE(expires_at, created_at + interval '72 hours') <= now()
                        ORDER BY id LIMIT 500 FOR UPDATE SKIP LOCKED)
                    RETURNING id, universe_id, channel, category, state, attempts
                 )
                 INSERT INTO communication_outbox_events (
                    outbox_id, universe_id, channel, category, event_type, state, reason_code,
                    attempt, actor_subject_hmac
                 ) SELECT id, universe_id, channel, category, 'suppressed', state,
                          'message_expired', attempts, $2
                   FROM expired",
                &[&channel.as_str(), &&actor_hmac(actor, evidence_key)[..]],
            )
            .await
            .map_err(database_error)?;
        if channel == CommunicationChannel::Sms {
            client
                .execute(
                    "UPDATE communication_phone_verifications
                     SET closed_at = now(), phone_number = NULL
                     WHERE closed_at IS NULL AND expires_at <= now()",
                    &[],
                )
                .await
                .map_err(database_error)?;
            client
                .execute(
                    "DELETE FROM communication_phone_verifications
                     WHERE created_at < now() - interval '7 days'",
                    &[],
                )
                .await
                .map_err(database_error)?;
        }
        Ok(expired)
    }

    /// Tells the operator whether a channel works (DLV-010).
    pub async fn report_channel_status(
        &self,
        channel: CommunicationChannel,
        state: &str,
        reason: Option<&str>,
        provider_key: Option<&str>,
        sent: bool,
    ) -> Result<(), CommunicationError> {
        let client = self.pool.get().await.map_err(database_error)?;
        client
            .execute(
                "INSERT INTO communication_channel_status AS current
                    (channel, state, reason, provider_key, last_sent_at)
                 VALUES ($1, $2, $3, $4, CASE WHEN $5 THEN now() END)
                 ON CONFLICT (channel) DO UPDATE
                 SET state = EXCLUDED.state, reason = EXCLUDED.reason,
                     provider_key = EXCLUDED.provider_key, updated_at = now(),
                     last_sent_at = COALESCE(EXCLUDED.last_sent_at, current.last_sent_at)",
                &[&channel.as_str(), &state, &reason, &provider_key, &sent],
            )
            .await
            .map_err(database_error)?;
        Ok(())
    }

    /// For the admin site.
    pub async fn communication_channel_statuses(
        &self,
    ) -> Result<Vec<CommunicationChannelStatus>, CommunicationError> {
        let client = self.pool.get().await.map_err(database_error)?;
        client
            .query(
                "SELECT channel, state, reason, provider_key,
                        EXTRACT(EPOCH FROM last_sent_at)::BIGINT AS last_sent_at_unix,
                        EXTRACT(EPOCH FROM updated_at)::BIGINT AS updated_at_unix,
                        updated_at > now() - interval '2 minutes' AS current
                 FROM communication_channel_status ORDER BY channel",
                &[],
            )
            .await
            .map_err(database_error)?
            .iter()
            .map(map_status)
            .collect()
    }
}

fn map_status(row: &Row) -> Result<CommunicationChannelStatus, CommunicationError> {
    Ok(CommunicationChannelStatus {
        channel: CommunicationChannel::parse(row.get("channel"))?,
        state: row.get("state"),
        reason: row.get("reason"),
        provider_key: row.get("provider_key"),
        last_sent_at_unix: row.get("last_sent_at_unix"),
        updated_at_unix: row.get("updated_at_unix"),
        current: row.get("current"),
    })
}

enum Burst {
    None,
    Summary(i64),
    Wait(i64),
}

/// Whether this notice is one of many. Decided here and not when notices are
/// queued, because there simultaneous battles would wait for each other.
async fn burst(
    client: &deadpool_postgres::Client,
    job: &CommunicationJob,
    notice_type: &str,
) -> Result<Burst, CommunicationError> {
    let row = client
        .query_one(
            "SELECT COUNT(*) FILTER (WHERE age < $5::BIGINT) AS recent,
                    $5::BIGINT - FLOOR(MIN(age))::BIGINT AS window_left,
                    COUNT(*) FILTER (WHERE waiting) AS waiting,
                    MIN(id) FILTER (WHERE waiting) AS first_waiting
             FROM (SELECT id,
                          EXTRACT(EPOCH FROM now() - CASE
                              WHEN state = 'sent' OR last_reason_code = 'grouped'
                              THEN terminal_at ELSE send_started_at END) AS age,
                          state IN ('pending', 'retry', 'leased') AND send_started_at IS NULL
                              AS waiting
                   FROM communication_outbox
                   WHERE universe_id = $1 AND user_id = $2 AND channel = $3 AND notice_type = $4
                     AND created_at > now() - interval '1 day') AS notices",
            &[
                &job.universe_id,
                &job.user_id,
                &job.channel.as_str(),
                &notice_type,
                &SUMMARY_WINDOW_SECONDS,
            ],
        )
        .await
        .map_err(database_error)?;
    let waiting: i64 = row.get("waiting");
    if row.get::<_, i64>("recent") >= SUMMARY_FROM - 1 {
        return Ok(Burst::Wait(
            row.get::<_, Option<i64>>("window_left")
                .unwrap_or(SUMMARY_WINDOW_SECONDS),
        ));
    }
    if waiting < SUMMARY_FROM {
        return Ok(Burst::None);
    }
    Ok(
        if row.get::<_, Option<i64>>("first_waiting") == Some(job.id) {
            Burst::Summary(waiting)
        } else {
            // The first one covers this message in a moment.
            Burst::Wait(5)
        },
    )
}
