//! Login and registration throttles.

use deadpool_postgres::{GenericClient, Transaction};

use super::types::{
    database_error, validate_digest, validate_optional_digest,
    validate_registration_throttle_policy, validate_throttle_policy, AuthAttemptScope,
    AuthRegistrationThrottlePolicy, AuthSessionError, AuthThrottlePolicy, AuthThrottleStatus,
};
use crate::Database;

impl Database {
    /// Aggregate active restrictions only. No account or network identifiers.
    pub async fn active_login_limits(&self) -> Result<(i64, i64), AuthSessionError> {
        let client = self
            .pool
            .get()
            .await
            .map_err(|error| AuthSessionError::Database(error.to_string()))?;
        let row=client.query_one("SELECT COUNT(*) FILTER(WHERE scope='account'), COUNT(*) FILTER(WHERE scope='ip') FROM auth_login_throttles WHERE blocked_until>now()",&[]).await.map_err(database_error)?;
        Ok((row.get(0), row.get(1)))
    }

    pub async fn auth_login_throttle_status(
        &self,
        account_digest: &[u8],
        ip_digest: Option<&[u8]>,
    ) -> Result<AuthThrottleStatus, AuthSessionError> {
        validate_digest(account_digest)?;
        validate_optional_digest(ip_digest)?;
        let client = self
            .pool
            .get()
            .await
            .map_err(|error| AuthSessionError::Database(error.to_string()))?;
        let rows = client
            .query(
                "SELECT GREATEST(1,
                        CEIL(EXTRACT(EPOCH FROM blocked_until - now())))::BIGINT AS retry_after
                 FROM auth_login_throttles
                 WHERE blocked_until > now()
                   AND ((scope = 'account' AND subject_digest = $1)
                     OR (scope = 'ip' AND subject_digest = $2))",
                &[&account_digest, &ip_digest],
            )
            .await
            .map_err(database_error)?;
        let retry_after_seconds = rows
            .iter()
            .map(|row| row.get::<_, i64>("retry_after"))
            .max()
            .unwrap_or(0);
        Ok(AuthThrottleStatus {
            blocked: retry_after_seconds > 0,
            retry_after_seconds,
        })
    }

    pub async fn record_auth_login_failure(
        &self,
        account_digest: &[u8],
        ip_digest: Option<&[u8]>,
        policy: AuthThrottlePolicy,
    ) -> Result<AuthThrottleStatus, AuthSessionError> {
        validate_digest(account_digest)?;
        validate_optional_digest(ip_digest)?;
        validate_throttle_policy(policy)?;
        let mut client = self
            .pool
            .get()
            .await
            .map_err(|error| AuthSessionError::Database(error.to_string()))?;
        let transaction = client.transaction().await.map_err(database_error)?;
        upsert_throttle(
            &transaction,
            "account",
            account_digest,
            policy.account_failure_limit,
            policy,
        )
        .await?;
        if let Some(ip_digest) = ip_digest {
            upsert_throttle(
                &transaction,
                "ip",
                ip_digest,
                policy.ip_failure_limit,
                policy,
            )
            .await?;
        }
        transaction.commit().await.map_err(database_error)?;
        self.auth_login_throttle_status(account_digest, ip_digest)
            .await
    }

    /// Atomically admits at most `attempt_limit` registration requests for a
    /// digest-only client IP in each bounded window. The attempt that reaches
    /// the limit is admitted; subsequent attempts are rejected.
    pub async fn admit_auth_registration(
        &self,
        ip_digest: &[u8],
        policy: AuthRegistrationThrottlePolicy,
    ) -> Result<AuthThrottleStatus, AuthSessionError> {
        self.admit_auth_attempt(AuthAttemptScope::RegistrationIp, ip_digest, policy)
            .await
    }

    /// Counts an attempt before it is made, so parallel guesses cannot exceed
    /// the limit. Callers forget the count with [`Self::clear_auth_attempts`]
    /// once the attempt succeeds, where only failures should count.
    pub async fn admit_auth_attempt(
        &self,
        scope: AuthAttemptScope,
        digest: &[u8],
        policy: AuthRegistrationThrottlePolicy,
    ) -> Result<AuthThrottleStatus, AuthSessionError> {
        validate_digest(digest)?;
        validate_registration_throttle_policy(policy)?;
        let mut client = self
            .pool
            .get()
            .await
            .map_err(|error| AuthSessionError::Database(error.to_string()))?;
        let transaction = client.transaction().await.map_err(database_error)?;
        // This lock also serializes the initially-absent row case, where
        // SELECT FOR UPDATE alone cannot prevent parallel admissions.
        transaction
            .execute(
                "SELECT pg_advisory_xact_lock(
                    hashtextextended($2 || encode($1::BYTEA, 'hex'), 0))",
                &[&digest, &scope.as_str()],
            )
            .await
            .map_err(database_error)?;
        let existing_block = transaction
            .query_opt(
                "SELECT GREATEST(1,
                        CEIL(EXTRACT(EPOCH FROM blocked_until - now())))::BIGINT AS retry_after
                 FROM auth_login_throttles
                 WHERE scope = $2
                   AND subject_digest = $1
                   AND blocked_until > now()
                 FOR UPDATE",
                &[&digest, &scope.as_str()],
            )
            .await
            .map_err(database_error)?;
        if let Some(row) = existing_block {
            let status = AuthThrottleStatus {
                blocked: true,
                retry_after_seconds: row.get("retry_after"),
            };
            transaction.commit().await.map_err(database_error)?;
            return Ok(status);
        }

        upsert_throttle(
            &transaction,
            scope.as_str(),
            digest,
            policy.attempt_limit,
            AuthThrottlePolicy {
                window_seconds: policy.window_seconds,
                account_failure_limit: policy.attempt_limit,
                ip_failure_limit: policy.attempt_limit,
                block_seconds: policy.block_seconds,
            },
        )
        .await?;
        transaction.commit().await.map_err(database_error)?;
        Ok(AuthThrottleStatus::default())
    }

    /// Takes back one attempt that [`Self::admit_auth_attempt`] counted and that
    /// was never made. Below the limit again, the subject is not blocked either.
    pub async fn refund_auth_attempt(
        &self,
        scope: AuthAttemptScope,
        digest: &[u8],
    ) -> Result<(), AuthSessionError> {
        validate_digest(digest)?;
        let client = self
            .pool
            .get()
            .await
            .map_err(|error| AuthSessionError::Database(error.to_string()))?;
        client
            .execute(
                "UPDATE auth_login_throttles
                 SET failure_count = failure_count - 1, blocked_until = NULL, updated_at = now()
                 WHERE scope = $1 AND subject_digest = $2 AND failure_count > 0",
                &[&scope.as_str(), &digest],
            )
            .await
            .map_err(database_error)?;
        Ok(())
    }

    pub async fn clear_auth_attempts(
        &self,
        scope: AuthAttemptScope,
        digest: &[u8],
    ) -> Result<(), AuthSessionError> {
        validate_digest(digest)?;
        let client = self
            .pool
            .get()
            .await
            .map_err(|error| AuthSessionError::Database(error.to_string()))?;
        client
            .execute(
                "DELETE FROM auth_login_throttles WHERE scope = $1 AND subject_digest = $2",
                &[&scope.as_str(), &digest],
            )
            .await
            .map_err(database_error)?;
        Ok(())
    }
}

pub(crate) async fn reset_throttles<C: GenericClient + Sync>(
    client: &C,
    account_digest: &[u8],
) -> Result<(), AuthSessionError> {
    client
        .execute(
            "DELETE FROM auth_login_throttles
             WHERE scope = 'account' AND subject_digest = $1",
            &[&account_digest],
        )
        .await
        .map_err(database_error)?;
    Ok(())
}

async fn upsert_throttle(
    transaction: &Transaction<'_>,
    scope: &str,
    digest: &[u8],
    limit: i32,
    policy: AuthThrottlePolicy,
) -> Result<(), AuthSessionError> {
    transaction
        .execute(
            "INSERT INTO auth_login_throttles (
                scope, subject_digest, window_started_at, failure_count, blocked_until, updated_at
             ) VALUES (
                $1, $2, now(), 1,
                CASE WHEN $3::INTEGER <= 1
                     THEN now() + ($4::BIGINT * interval '1 second') END,
                now()
             )
             ON CONFLICT (scope, subject_digest) DO UPDATE SET
                window_started_at = CASE
                    WHEN auth_login_throttles.window_started_at
                         <= now() - ($5::BIGINT * interval '1 second')
                    THEN now() ELSE auth_login_throttles.window_started_at END,
                failure_count = CASE
                    WHEN auth_login_throttles.window_started_at
                         <= now() - ($5::BIGINT * interval '1 second')
                    THEN 1 ELSE LEAST($3, auth_login_throttles.failure_count + 1) END,
                blocked_until = CASE
                    WHEN auth_login_throttles.blocked_until > now()
                    THEN auth_login_throttles.blocked_until
                    WHEN (CASE
                        WHEN auth_login_throttles.window_started_at
                             <= now() - ($5::BIGINT * interval '1 second')
                        THEN 1 ELSE auth_login_throttles.failure_count + 1 END) >= $3
                    THEN now() + ($4::BIGINT * interval '1 second')
                    ELSE NULL END,
                updated_at = now()",
            &[
                &scope,
                &digest,
                &limit,
                &policy.block_seconds,
                &policy.window_seconds,
            ],
        )
        .await
        .map_err(database_error)?;
    Ok(())
}
