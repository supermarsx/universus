//! What an account has to do before it may go on: verify its address, accept the
//! terms, and solve a challenge after repeated failures.

use platform_auth::AcceptedTerms;
use serde_json::json;
use tokio_postgres::GenericClient;

use super::types::{database_error, validate_digest, AuthAttemptScope, AuthSessionError};
use crate::{notify, Database, NotificationInput};

/// How far the attempts of a subject have come.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct AuthAttemptCount {
    pub failures: i32,
    /// Greater than 0 while further attempts are refused.
    pub blocked_seconds: i64,
}

/// Whether an account may buy, trade, write messages and chat (IDN-005). Ask in
/// the transaction of the action, and refuse with the code `email_unverified`.
/// `false` for an unknown account.
pub async fn email_is_verified(
    client: &impl GenericClient,
    user_id: i32,
) -> Result<bool, tokio_postgres::Error> {
    Ok(client
        .query_opt(
            "SELECT email_verified FROM users WHERE id = $1",
            &[&user_id],
        )
        .await?
        .is_some_and(|row| row.get("email_verified")))
}

/// Records what a person confirmed. Doing it again keeps the first time.
pub(crate) async fn insert_terms_acceptance(
    client: &impl GenericClient,
    user_id: i32,
    terms: &AcceptedTerms,
) -> Result<(), tokio_postgres::Error> {
    client
        .execute(
            "INSERT INTO account_terms_acceptances (user_id, terms_version, minimum_age)
             VALUES ($1, $2, $3) ON CONFLICT DO NOTHING",
            &[&user_id, &terms.version, &terms.minimum_age],
        )
        .await?;
    Ok(())
}

impl Database {
    pub async fn accept_terms(
        &self,
        user_id: i32,
        terms: &AcceptedTerms,
    ) -> Result<(), AuthSessionError> {
        let client = self.auth_client().await?;
        insert_terms_acceptance(&**client, user_id, terms)
            .await
            .map_err(database_error)
    }

    /// Tells players in the game and by email that the time to verify their
    /// address ends within `days`. Once for each limit, and only before it.
    /// Returns how many were told.
    pub async fn warn_unverified_accounts(&self, days: i32, limit: i64) -> Result<u64, String> {
        let failed = |error: tokio_postgres::Error| error.to_string();
        let mut client = self.pool.get().await.map_err(|error| error.to_string())?;
        let mut told = 0;
        for _ in 0..limit {
            let transaction = client.transaction().await.map_err(failed)?;
            // The lock keeps the address from being verified in between, and a
            // second scheduler from telling the player as well.
            let Some(account) = transaction
                .query_opt(
                    "UPDATE users SET verification_warned_at = now()
                     WHERE id = (
                        SELECT id FROM users
                        WHERE NOT email_verified AND verification_warned_at IS NULL
                          AND verification_due_at > now()
                          AND verification_due_at <= now() + make_interval(days => $1)
                          AND NULLIF(BTRIM(email), '') IS NOT NULL AND universe_id IS NOT NULL
                          AND NOT is_banned AND NOT privacy_erasure_pending
                          AND privacy_erased_at IS NULL
                          AND NOT EXISTS (SELECT 1 FROM bot_profiles WHERE user_id = users.id)
                        ORDER BY verification_due_at LIMIT 1 FOR UPDATE SKIP LOCKED)
                     RETURNING id, EXTRACT(EPOCH FROM verification_due_at)::BIGINT AS due_at,
                               to_char(verification_due_at AT TIME ZONE 'UTC',
                                       'YYYY-MM-DD HH24:MI') || ' UTC' AS due",
                    &[&days],
                )
                .await
                .map_err(failed)?
            else {
                break;
            };
            let (user_id, due_at): (i32, i64) = (account.get("id"), account.get("due_at"));
            let message = format!(
                "Confirm your email address by {}. After that you cannot play until you confirm \
                 it. Under Account, Email address, you can ask for a new link.",
                account.get::<_, &str>("due")
            );
            let notice = NotificationInput {
                metadata: Some(json!({ "dueAt": due_at })),
                ..NotificationInput::new(
                    user_id,
                    "verification_reminder",
                    "Confirm your email address",
                    &message,
                )
            };
            notify(&transaction, &notice)
                .await
                .map_err(|error| error.to_string())?;
            transaction
                .execute(
                    "WITH queued AS (
                        INSERT INTO communication_outbox (
                            universe_id, user_id, channel, category, template_key,
                            payload_identity, idempotency_key, expires_at
                        )
                        SELECT universe_id, id, 'email', 'security', 'verification_reminder',
                               'security_event:' || replace(gen_random_uuid()::TEXT, '-', ''),
                               'auth.verification_reminder.' || id || '.' || $2::BIGINT,
                               verification_due_at
                        FROM users WHERE id = $1
                        RETURNING id, universe_id, channel, category, state, attempts
                     )
                     INSERT INTO communication_outbox_events (
                        outbox_id, universe_id, channel, category, event_type, state, attempt,
                        actor_subject_hmac
                     ) SELECT id, universe_id, channel, category, 'enqueued', state, attempts,
                              sha256('service:scheduler'::BYTEA)
                       FROM queued",
                    &[&user_id, &due_at],
                )
                .await
                .map_err(failed)?;
            transaction.commit().await.map_err(failed)?;
            told += 1;
        }
        Ok(told)
    }

    pub async fn auth_attempt_count(
        &self,
        scope: AuthAttemptScope,
        digest: &[u8],
        window_seconds: i64,
    ) -> Result<AuthAttemptCount, AuthSessionError> {
        validate_digest(digest)?;
        let client = self.auth_client().await?;
        Ok(client
            .query_opt(
                "SELECT CASE WHEN window_started_at > now() - ($3::BIGINT * interval '1 second')
                             THEN failure_count ELSE 0 END AS failures,
                        GREATEST(0, CEIL(EXTRACT(EPOCH FROM blocked_until - now())))::BIGINT
                            AS blocked_seconds
                 FROM auth_login_throttles WHERE scope = $1 AND subject_digest = $2",
                &[&scope.as_str(), &digest, &window_seconds],
            )
            .await
            .map_err(database_error)?
            .map(|row| AuthAttemptCount {
                failures: row.get("failures"),
                blocked_seconds: row.get::<_, Option<i64>>("blocked_seconds").unwrap_or(0),
            })
            .unwrap_or_default())
    }

    /// Uses a solved challenge up. `false` if it was used before. The entry has
    /// to outlast the challenge.
    pub async fn use_challenge(
        &self,
        digest: &[u8],
        keep_seconds: i64,
    ) -> Result<bool, AuthSessionError> {
        validate_digest(digest)?;
        let client = self.auth_client().await?;
        client
            .execute(
                "DELETE FROM auth_used_challenges WHERE expires_at <= now()",
                &[],
            )
            .await
            .map_err(database_error)?;
        client
            .execute(
                "INSERT INTO auth_used_challenges (challenge_digest, expires_at)
                 VALUES ($1, now() + ($2::BIGINT * interval '1 second'))
                 ON CONFLICT DO NOTHING",
                &[&digest, &keep_seconds],
            )
            .await
            .map(|used| used == 1)
            .map_err(database_error)
    }
}
