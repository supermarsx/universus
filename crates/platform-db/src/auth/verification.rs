//! What an account has to do before it may go on: verify its address, accept the
//! terms, and solve a challenge after repeated failures.

use platform_auth::AcceptedTerms;
use tokio_postgres::GenericClient;

use super::types::{database_error, validate_digest, AuthAttemptScope, AuthSessionError};
use crate::Database;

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
