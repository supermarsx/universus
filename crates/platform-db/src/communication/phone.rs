//! Phone numbers, the codes that verify them, and what SMS may cost.

use rand::RngCore;
use subtle::ConstantTimeEq;
use tokio_postgres::Transaction;

use super::delivery::destination_hmac;
use super::{
    actor_hmac, database_error, encode_hex, insert_control_event, mask_destination,
    CommunicationActor, CommunicationChannel, CommunicationError, CommunicationEvidenceKey,
    CommunicationJob, COMMUNICATION_SCOPE_CONTACT_VERIFY,
};
use crate::notifications::consent_to_channel;
use crate::Database;

pub const PHONE_CODE_SECONDS: i64 = 600;
pub const PHONE_CODE_TRIES: i32 = 5;
const REQUESTS_PER_HOUR: i64 = 3;
const REQUESTS_PER_DAY: i64 = 5;
/// Across all accounts, so that nobody can flood a stranger's phone.
const REQUESTS_PER_NUMBER_AND_DAY: i64 = 3;
const PHONE_ACTOR: &str = "service:app-api-gateway";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PhoneRequest {
    /// A code is on its way.
    Queued,
    SmsOff,
    NumberNotAccepted,
    TooManyRequests,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PhoneCodeCheck {
    Verified,
    Wrong,
    /// No open request: never made, too old, or too many wrong codes.
    NoRequest,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PhoneState {
    /// `+***1234`
    pub verified_number: Option<String>,
    pub code_requested: bool,
    /// The player agreed to game messages by SMS.
    pub consent: bool,
    pub sms_available: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SmsSettings {
    pub enabled: bool,
    pub part_price_micros: i64,
    pub player_daily_micros: i64,
    pub player_monthly_micros: i64,
    pub total_daily_micros: i64,
    pub total_monthly_micros: i64,
    /// For example `+351`. Empty accepts no number.
    pub allowed_prefixes: Vec<String>,
}

/// SMS is switched on, a provider is configured and the service is running.
const AVAILABLE: &str = "SELECT settings.enabled AND status.state = 'ready'
        AND status.updated_at > now() - interval '2 minutes' AS available,
        settings.allowed_prefixes
     FROM communication_sms_settings AS settings
     JOIN communication_channel_status AS status ON status.channel = 'sms'";

fn valid_number(number: &str) -> bool {
    number.strip_prefix('+').is_some_and(|digits| {
        (7..=15).contains(&digits.len())
            && !digits.starts_with('0')
            && digits.bytes().all(|digit| digit.is_ascii_digit())
    })
}

impl Database {
    /// Queues a code for a number the player wants to use. Asking is also the
    /// consent to get this one message.
    pub async fn request_phone_verification(
        &self,
        user_id: i32,
        number: &str,
        key: &CommunicationEvidenceKey,
    ) -> Result<PhoneRequest, CommunicationError> {
        if !valid_number(number) {
            return Ok(PhoneRequest::NumberNotAccepted);
        }
        let digest = destination_hmac(key, number);
        let mut client = self.pool.get().await.map_err(database_error)?;
        let transaction = client.transaction().await.map_err(database_error)?;
        let universe_id: i64 = transaction
            .query_opt(
                "SELECT universe_id FROM users
                 WHERE id = $1 AND universe_id IS NOT NULL AND NOT is_banned
                   AND privacy_erased_at IS NULL AND NOT privacy_erasure_pending
                 FOR UPDATE",
                &[&user_id],
            )
            .await
            .map_err(database_error)?
            .ok_or(CommunicationError::NotFound)?
            .get("universe_id");
        // After the account, so two requests never wait for each other in turn.
        transaction
            .execute(
                "SELECT pg_advisory_xact_lock(hashtextextended(encode($1, 'hex'), 170))",
                &[&&digest[..]],
            )
            .await
            .map_err(database_error)?;
        let offer = transaction
            .query_one(AVAILABLE, &[])
            .await
            .map_err(database_error)?;
        if !offer.get::<_, bool>("available") {
            return Ok(PhoneRequest::SmsOff);
        }
        let blocked = transaction
            .query_opt(
                "SELECT 1 FROM communication_blocks WHERE channel = 'sms' AND address_hmac = $1",
                &[&&digest[..]],
            )
            .await
            .map_err(database_error)?;
        let prefixes: Vec<String> = offer.get("allowed_prefixes");
        if blocked.is_some() || !prefixes.iter().any(|prefix| number.starts_with(prefix)) {
            return Ok(PhoneRequest::NumberNotAccepted);
        }
        let counts = transaction
            .query_one(
                "SELECT COUNT(*) FILTER (WHERE user_id = $1
                            AND created_at > now() - interval '1 hour') AS hour,
                        COUNT(*) FILTER (WHERE user_id = $1) AS day,
                        COUNT(*) FILTER (WHERE phone_hmac = $2) AS number
                 FROM communication_phone_verifications
                 WHERE (user_id = $1 OR phone_hmac = $2)
                   AND created_at > now() - interval '1 day'",
                &[&user_id, &&digest[..]],
            )
            .await
            .map_err(database_error)?;
        if counts.get::<_, i64>("hour") >= REQUESTS_PER_HOUR
            || counts.get::<_, i64>("day") >= REQUESTS_PER_DAY
            || counts.get::<_, i64>("number") >= REQUESTS_PER_NUMBER_AND_DAY
        {
            return Ok(PhoneRequest::TooManyRequests);
        }
        transaction
            .execute(
                "UPDATE communication_phone_verifications
                 SET closed_at = now(), phone_number = NULL
                 WHERE user_id = $1 AND closed_at IS NULL",
                &[&user_id],
            )
            .await
            .map_err(database_error)?;
        let mut random = [0_u8; 32];
        rand::rngs::OsRng.fill_bytes(&mut random);
        let event_id = encode_hex(&random);
        transaction
            .execute(
                "INSERT INTO communication_phone_verifications
                    (event_id, universe_id, user_id, phone_number, phone_hmac, expires_at)
                 VALUES ($1, $2, $3, $4, $5, now() + ($6::BIGINT * interval '1 second'))",
                &[
                    &event_id,
                    &universe_id,
                    &user_id,
                    &number,
                    &&digest[..],
                    &PHONE_CODE_SECONDS,
                ],
            )
            .await
            .map_err(database_error)?;
        transaction
            .execute(
                "WITH queued AS (
                    INSERT INTO communication_outbox (
                        universe_id, user_id, channel, category, template_key,
                        payload_identity, idempotency_key, expires_at
                    ) VALUES ($1, $2, 'sms', 'transactional', 'phone_verification',
                              'account_event:' || $3, 'phone.' || $3,
                              now() + ($4::BIGINT * interval '1 second'))
                    RETURNING id, universe_id, channel, category, state, attempts
                 )
                 INSERT INTO communication_outbox_events (
                    outbox_id, universe_id, channel, category, event_type, state, attempt,
                    actor_subject_hmac
                 ) SELECT id, universe_id, channel, category, 'enqueued', state, attempts, $5
                   FROM queued",
                &[
                    &universe_id,
                    &user_id,
                    &event_id,
                    &PHONE_CODE_SECONDS,
                    &&key.evidence_hmac("communication.actor", PHONE_ACTOR)[..],
                ],
            )
            .await
            .map_err(database_error)?;
        transaction.commit().await.map_err(database_error)?;
        Ok(PhoneRequest::Queued)
    }

    /// Checks a code. `code_of` computes the code of a request; the database
    /// cannot. The right code saves the number and the consent to game messages
    /// by SMS; which types are sent stays the player's choice per type.
    pub async fn verify_phone_code(
        &self,
        user_id: i32,
        code: &str,
        code_of: impl Fn(&str) -> String + Send,
        key: &CommunicationEvidenceKey,
    ) -> Result<PhoneCodeCheck, CommunicationError> {
        let mut client = self.pool.get().await.map_err(database_error)?;
        let transaction = client.transaction().await.map_err(database_error)?;
        // The account first, in the order in which requests are made.
        transaction
            .query_opt("SELECT 1 FROM users WHERE id = $1 FOR UPDATE", &[&user_id])
            .await
            .map_err(database_error)?;
        let request = transaction
            .query_opt(
                "UPDATE communication_phone_verifications SET tries = tries + 1
                 WHERE user_id = $1 AND closed_at IS NULL AND expires_at > now() AND tries < $2
                 RETURNING event_id, universe_id, phone_number, tries",
                &[&user_id, &PHONE_CODE_TRIES],
            )
            .await
            .map_err(database_error)?;
        let Some(request) = request else {
            return Ok(PhoneCodeCheck::NoRequest);
        };
        let event_id: String = request.get("event_id");
        let expected = code_of(&event_id);
        let right = expected.len() == code.len()
            && expected.as_bytes().ct_eq(code.as_bytes()).unwrap_u8() == 1;
        if right || request.get::<_, i32>("tries") >= PHONE_CODE_TRIES {
            transaction
                .execute(
                    "UPDATE communication_phone_verifications
                     SET closed_at = now(), phone_number = NULL WHERE event_id = $1",
                    &[&event_id],
                )
                .await
                .map_err(database_error)?;
        }
        if right {
            let number: String = request.get("phone_number");
            save_number(
                &transaction,
                request.get("universe_id"),
                user_id,
                Some(&number),
                key,
            )
            .await?;
            consent_to_channel(&transaction, user_id, "sms")
                .await
                .map_err(database_error)?;
        }
        transaction.commit().await.map_err(database_error)?;
        Ok(if right {
            PhoneCodeCheck::Verified
        } else {
            PhoneCodeCheck::Wrong
        })
    }

    /// Forgets the number and withdraws the consent.
    pub async fn remove_phone_number(
        &self,
        user_id: i32,
        key: &CommunicationEvidenceKey,
    ) -> Result<(), CommunicationError> {
        let mut client = self.pool.get().await.map_err(database_error)?;
        let transaction = client.transaction().await.map_err(database_error)?;
        let universe_id: i64 = transaction
            .query_opt(
                "SELECT universe_id FROM users WHERE id = $1 AND universe_id IS NOT NULL
                 FOR UPDATE",
                &[&user_id],
            )
            .await
            .map_err(database_error)?
            .ok_or(CommunicationError::NotFound)?
            .get("universe_id");
        transaction
            .execute(
                "UPDATE communication_phone_verifications
                 SET closed_at = now(), phone_number = NULL
                 WHERE user_id = $1 AND closed_at IS NULL",
                &[&user_id],
            )
            .await
            .map_err(database_error)?;
        save_number(&transaction, universe_id, user_id, None, key).await?;
        withdraw_consent(&transaction, user_id, CommunicationChannel::Sms).await?;
        transaction.commit().await.map_err(database_error)
    }

    pub async fn phone_state(&self, user_id: i32) -> Result<PhoneState, CommunicationError> {
        let client = self.pool.get().await.map_err(database_error)?;
        let offer = client
            .query_one(AVAILABLE, &[])
            .await
            .map_err(database_error)?;
        let row = client
            .query_opt(
                "SELECT CASE WHEN phone_verified THEN phone_number END AS number,
                        EXISTS (SELECT 1 FROM communication_phone_verifications AS request
                                WHERE request.user_id = users.id AND closed_at IS NULL
                                  AND expires_at > now()) AS code_requested,
                        COALESCE((SELECT enabled FROM privacy_communication_preferences AS chosen
                                  WHERE chosen.universe_id = users.universe_id
                                    AND chosen.user_id = users.id AND chosen.channel = 'sms'
                                    AND chosen.category = 'gameplay_digest'), FALSE) AS consent
                 FROM users WHERE id = $1",
                &[&user_id],
            )
            .await
            .map_err(database_error)?
            .ok_or(CommunicationError::NotFound)?;
        Ok(PhoneState {
            verified_number: row
                .get::<_, Option<String>>("number")
                .map(|number| mask_destination(CommunicationChannel::Sms, &number))
                .transpose()?,
            code_requested: row.get("code_requested"),
            consent: row.get("consent"),
            sms_available: offer.get("available"),
        })
    }

    pub async fn sms_settings(&self) -> Result<SmsSettings, CommunicationError> {
        let client = self.pool.get().await.map_err(database_error)?;
        let row = client
            .query_one(
                "SELECT enabled, part_price_micros, player_daily_micros, player_monthly_micros,
                        total_daily_micros, total_monthly_micros, allowed_prefixes
                 FROM communication_sms_settings",
                &[],
            )
            .await
            .map_err(database_error)?;
        Ok(SmsSettings {
            enabled: row.get("enabled"),
            part_price_micros: row.get("part_price_micros"),
            player_daily_micros: row.get("player_daily_micros"),
            player_monthly_micros: row.get("player_monthly_micros"),
            total_daily_micros: row.get("total_daily_micros"),
            total_monthly_micros: row.get("total_monthly_micros"),
            allowed_prefixes: row.get("allowed_prefixes"),
        })
    }

    /// Gives back the cost of an attempt that the provider did not take.
    pub async fn release_sms_cost(&self, job: &CommunicationJob) -> Result<(), CommunicationError> {
        let client = self.pool.get().await.map_err(database_error)?;
        client
            .execute(
                "DELETE FROM communication_sms_spend WHERE outbox_id = $1 AND attempt = $2",
                &[&job.id, &job.attempts],
            )
            .await
            .map_err(database_error)?;
        Ok(())
    }
}

/// Reserves the cost of one attempt, or names the limit it would exceed. The
/// lock on the settings makes simultaneous attempts count one after another.
pub(super) async fn reserve_cost(
    transaction: &Transaction<'_>,
    job: &CommunicationJob,
    parts: i32,
) -> Result<Option<&'static str>, CommunicationError> {
    let settings = transaction
        .query_one(
            "SELECT part_price_micros * $1::INTEGER AS amount, player_daily_micros,
                    player_monthly_micros, total_daily_micros, total_monthly_micros
             FROM communication_sms_settings FOR UPDATE",
            &[&parts],
        )
        .await
        .map_err(database_error)?;
    let amount: i64 = settings.get("amount");
    let spent = transaction
        .query_one(
            "SELECT COALESCE(SUM(amount_micros) FILTER (
                        WHERE user_id = $1 AND spent_at >= date_trunc('day', now())), 0)::BIGINT
                        AS player_daily_micros,
                    COALESCE(SUM(amount_micros) FILTER (WHERE user_id = $1), 0)::BIGINT
                        AS player_monthly_micros,
                    COALESCE(SUM(amount_micros) FILTER (
                        WHERE spent_at >= date_trunc('day', now())), 0)::BIGINT
                        AS total_daily_micros,
                    COALESCE(SUM(amount_micros), 0)::BIGINT AS total_monthly_micros
             FROM communication_sms_spend WHERE spent_at >= date_trunc('month', now())",
            &[&job.user_id],
        )
        .await
        .map_err(database_error)?;
    for (limit, reason) in [
        ("player_daily_micros", "sms_player_daily_limit"),
        ("player_monthly_micros", "sms_player_monthly_limit"),
        ("total_daily_micros", "sms_total_daily_limit"),
        ("total_monthly_micros", "sms_total_monthly_limit"),
    ] {
        if spent.get::<_, i64>(limit).saturating_add(amount) > settings.get::<_, i64>(limit) {
            return Ok(Some(reason));
        }
    }
    transaction
        .execute(
            "INSERT INTO communication_sms_spend
                (outbox_id, attempt, user_id, parts, amount_micros)
             VALUES ($1, $2, $3, $4, $5)",
            &[&job.id, &job.attempts, &job.user_id, &parts, &amount],
        )
        .await
        .map_err(database_error)?;
    Ok(None)
}

pub(super) async fn withdraw_consent(
    transaction: &Transaction<'_>,
    user_id: i32,
    channel: CommunicationChannel,
) -> Result<(), CommunicationError> {
    transaction
        .execute(
            "SELECT set_config('app.privacy_actor_type', 'user', TRUE),
                    set_config('app.privacy_actor_user_id', $1::INTEGER::TEXT, TRUE)",
            &[&user_id],
        )
        .await
        .map_err(database_error)?;
    transaction
        .execute(
            "INSERT INTO privacy_communication_preferences AS current
                (universe_id, user_id, channel, category, enabled)
             SELECT universe_id, id, $2, 'gameplay_digest', FALSE
             FROM users WHERE id = $1 AND universe_id IS NOT NULL
             ON CONFLICT (universe_id, user_id, channel, category) DO UPDATE
             SET enabled = FALSE WHERE current.enabled",
            &[&user_id, &channel.as_str()],
        )
        .await
        .map_err(database_error)?;
    Ok(())
}

/// Changes the number with the evidence that the contact trigger demands.
async fn save_number(
    transaction: &Transaction<'_>,
    universe_id: i64,
    user_id: i32,
    number: Option<&str>,
    key: &CommunicationEvidenceKey,
) -> Result<(), CommunicationError> {
    let actor = CommunicationActor::authenticated_service(
        PHONE_ACTOR,
        universe_id,
        [COMMUNICATION_SCOPE_CONTACT_VERIFY],
    )?;
    let actor_digest = actor_hmac(&actor, key);
    transaction
        .execute(
            "SELECT set_config('app.communication_actor_subject_hmac', $1, TRUE),
                    set_config('app.communication_change_reason', 'player_phone_change', TRUE)",
            &[&encode_hex(&actor_digest)],
        )
        .await
        .map_err(database_error)?;
    transaction
        .execute(
            "UPDATE users SET phone_number = $2 WHERE id = $1",
            &[&user_id, &number],
        )
        .await
        .map_err(database_error)?;
    let Some(number) = number else {
        transaction
            .execute(
                "UPDATE users SET phone_verified = FALSE, phone_verified_at = NULL WHERE id = $1",
                &[&user_id],
            )
            .await
            .map_err(database_error)?;
        return Ok(());
    };
    transaction
        .execute(
            "UPDATE users SET phone_verified = TRUE, phone_verified_at = now() WHERE id = $1",
            &[&user_id],
        )
        .await
        .map_err(database_error)?;
    let version: i64 = transaction
        .query_one(
            "INSERT INTO communication_contact_versions (universe_id, user_id, channel)
             VALUES ($1, $2, 'sms')
             ON CONFLICT (universe_id, user_id, channel) DO UPDATE
             SET version = communication_contact_versions.version + 1, updated_at = now()
             RETURNING version",
            &[&universe_id, &user_id],
        )
        .await
        .map_err(database_error)?
        .get("version");
    transaction
        .execute(
            "INSERT INTO communication_verified_contacts (
                universe_id, user_id, channel, destination_hmac, destination_masked,
                verification_method, expires_at, retention_until, version
             ) VALUES ($1, $2, 'sms', $3, $4, 'sms_code', now() + interval '365 days',
                       now() + interval '455 days', $5)
             ON CONFLICT (universe_id, user_id, channel) DO UPDATE
             SET destination_hmac = EXCLUDED.destination_hmac,
                 destination_masked = EXCLUDED.destination_masked,
                 verification_method = EXCLUDED.verification_method,
                 verified_at = now(), expires_at = EXCLUDED.expires_at, revoked_at = NULL,
                 version = EXCLUDED.version, retention_until = EXCLUDED.retention_until",
            &[
                &universe_id,
                &user_id,
                &&destination_hmac(key, number)[..],
                &mask_destination(CommunicationChannel::Sms, number)?,
                &version,
            ],
        )
        .await
        .map_err(database_error)?;
    insert_control_event(
        transaction,
        universe_id,
        Some(user_id),
        "verified_contact",
        CommunicationChannel::Sms,
        None,
        "verified",
        "sms_code_entered",
        version,
        actor_digest,
    )
    .await
}
