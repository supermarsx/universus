//! TOTP enrolment, code checks and recovery codes.

use deadpool_postgres::Transaction;
use platform_auth::{matching_totp_step, SealedSecret, SecretKeyring};
use tokio_postgres::Row;

use super::action_tokens::queue_notice;
use super::sessions::locked_principal;
use super::types::{database_error, parse_account_id, validate_digest, AuthSessionError};
use crate::{CommunicationEvidenceKey, Database};

/// An enrolment must be confirmed this soon.
const ENROLMENT_SECONDS: i64 = 900;

/// A code as typed, and its digest in case it is a recovery code.
#[derive(Clone)]
pub struct SecondFactorAttempt {
    pub code: String,
    pub recovery_digest: Option<Vec<u8>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SecondFactorOutcome {
    Accepted,
    Rejected,
    NotEnrolled,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SecondFactorStatus {
    pub enrolled: bool,
    pub recovery_codes_left: i64,
}

impl Database {
    pub async fn second_factor_status(
        &self,
        account_id: &str,
    ) -> Result<SecondFactorStatus, AuthSessionError> {
        let user_id = parse_account_id(account_id)?;
        let row = self
            .auth_client()
            .await?
            .query_one(
                "SELECT EXISTS (SELECT 1 FROM auth_second_factors
                                WHERE user_id = $1 AND confirmed_at IS NOT NULL) AS enrolled,
                        (SELECT COUNT(*) FROM auth_recovery_codes
                         WHERE user_id = $1 AND used_at IS NULL) AS recovery_codes_left",
                &[&user_id],
            )
            .await
            .map_err(database_error)?;
        Ok(SecondFactorStatus {
            enrolled: row.get("enrolled"),
            recovery_codes_left: row.get("recovery_codes_left"),
        })
    }

    /// Stores a secret that protects nothing until it is confirmed. `false` if
    /// the account already has a confirmed factor, which must be removed first.
    pub async fn begin_second_factor(
        &self,
        account_id: &str,
        secret: &SealedSecret,
    ) -> Result<bool, AuthSessionError> {
        let user_id = parse_account_id(account_id)?;
        let stored = self
            .auth_client()
            .await?
            .execute(
                "INSERT INTO auth_second_factors (
                    user_id, secret_key_id, secret_nonce, secret_ciphertext
                 ) SELECT id, $2, $3, $4 FROM users WHERE id = $1 AND season_owner_id IS NULL
                 ON CONFLICT (user_id) DO UPDATE
                 SET secret_key_id = EXCLUDED.secret_key_id,
                     secret_nonce = EXCLUDED.secret_nonce,
                     secret_ciphertext = EXCLUDED.secret_ciphertext,
                     created_at = now(), last_used_step = 0
                 WHERE auth_second_factors.confirmed_at IS NULL",
                &[&user_id, &secret.key_id, &secret.nonce, &secret.ciphertext],
            )
            .await
            .map_err(database_error)?;
        Ok(stored == 1)
    }

    /// Confirms an enrolment with its first code and marks the session that
    /// did it as verified.
    pub async fn confirm_second_factor(
        &self,
        account_id: &str,
        session_id: &str,
        code: &str,
        recovery_digests: &[Vec<u8>],
        keyring: &SecretKeyring,
        key: &CommunicationEvidenceKey,
    ) -> Result<SecondFactorOutcome, AuthSessionError> {
        let user_id = parse_account_id(account_id)?;
        let mut client = self.auth_client().await?;
        let transaction = client.transaction().await.map_err(database_error)?;
        let account = locked_principal(&transaction, user_id).await?;
        let factor = transaction
            .query_opt(
                "SELECT secret_key_id, secret_nonce, secret_ciphertext, last_used_step,
                        FLOOR(EXTRACT(EPOCH FROM now()))::BIGINT AS now_unix
                 FROM auth_second_factors
                 WHERE user_id = $1 AND confirmed_at IS NULL
                   AND created_at > now() - ($2::BIGINT * interval '1 second')
                 FOR UPDATE",
                &[&user_id, &ENROLMENT_SECONDS],
            )
            .await
            .map_err(database_error)?;
        let Some(factor) = factor else {
            return Ok(SecondFactorOutcome::NotEnrolled);
        };
        let Some(step) = totp_step(&factor, user_id, code, keyring)? else {
            return Ok(SecondFactorOutcome::Rejected);
        };
        transaction
            .execute(
                "UPDATE auth_second_factors SET confirmed_at = now(), last_used_step = $2
                 WHERE user_id = $1",
                &[&user_id, &step],
            )
            .await
            .map_err(database_error)?;
        replace_recovery_codes(&transaction, user_id, recovery_digests).await?;
        transaction
            .execute(
                "UPDATE auth_sessions SET second_factor_at = now()
                 WHERE session_id = $1 AND user_id = $2 AND revoked_at IS NULL",
                &[&session_id, &user_id],
            )
            .await
            .map_err(database_error)?;
        queue_notice(
            &transaction,
            account.universe_id,
            user_id,
            "second_factor_enabled",
            key,
        )
        .await?;
        transaction.commit().await.map_err(database_error)?;
        Ok(SecondFactorOutcome::Accepted)
    }

    /// Checks a code and uses it up.
    pub async fn verify_second_factor(
        &self,
        account_id: &str,
        attempt: &SecondFactorAttempt,
        keyring: &SecretKeyring,
    ) -> Result<SecondFactorOutcome, AuthSessionError> {
        let user_id = parse_account_id(account_id)?;
        let mut client = self.auth_client().await?;
        let transaction = client.transaction().await.map_err(database_error)?;
        let outcome = accept_code(&transaction, user_id, attempt, keyring).await?;
        transaction.commit().await.map_err(database_error)?;
        Ok(outcome)
    }

    /// Issues new recovery codes; the old ones stop working.
    pub async fn renew_recovery_codes(
        &self,
        account_id: &str,
        recovery_digests: &[Vec<u8>],
    ) -> Result<bool, AuthSessionError> {
        let user_id = parse_account_id(account_id)?;
        let mut client = self.auth_client().await?;
        let transaction = client.transaction().await.map_err(database_error)?;
        let enrolled = transaction
            .query_opt(
                "SELECT 1 FROM auth_second_factors
                 WHERE user_id = $1 AND confirmed_at IS NOT NULL FOR UPDATE",
                &[&user_id],
            )
            .await
            .map_err(database_error)?
            .is_some();
        if enrolled {
            replace_recovery_codes(&transaction, user_id, recovery_digests).await?;
        }
        transaction.commit().await.map_err(database_error)?;
        Ok(enrolled)
    }

    /// Removes the factor if the code is accepted, and tells the player.
    pub async fn remove_second_factor(
        &self,
        account_id: &str,
        attempt: &SecondFactorAttempt,
        keyring: &SecretKeyring,
        key: &CommunicationEvidenceKey,
    ) -> Result<SecondFactorOutcome, AuthSessionError> {
        let user_id = parse_account_id(account_id)?;
        let mut client = self.auth_client().await?;
        let transaction = client.transaction().await.map_err(database_error)?;
        let account = locked_principal(&transaction, user_id).await?;
        let outcome = accept_code(&transaction, user_id, attempt, keyring).await?;
        if outcome == SecondFactorOutcome::Accepted {
            transaction
                .execute(
                    "DELETE FROM auth_second_factors WHERE user_id = $1",
                    &[&user_id],
                )
                .await
                .map_err(database_error)?;
            queue_notice(
                &transaction,
                account.universe_id,
                user_id,
                "second_factor_removed",
                key,
            )
            .await?;
        }
        transaction.commit().await.map_err(database_error)?;
        Ok(outcome)
    }
}

/// Name under which a TOTP secret is encrypted, which ties it to its account.
pub fn second_factor_owner(account_id: &str) -> String {
    format!("totp:{account_id}")
}

/// The row lock makes parallel uses of one code wait for each other, so only
/// the first is accepted.
async fn accept_code(
    transaction: &Transaction<'_>,
    user_id: i32,
    attempt: &SecondFactorAttempt,
    keyring: &SecretKeyring,
) -> Result<SecondFactorOutcome, AuthSessionError> {
    let factor = transaction
        .query_opt(
            "SELECT secret_key_id, secret_nonce, secret_ciphertext, last_used_step,
                    FLOOR(EXTRACT(EPOCH FROM clock_timestamp()))::BIGINT AS now_unix
             FROM auth_second_factors
             WHERE user_id = $1 AND confirmed_at IS NOT NULL
             FOR UPDATE",
            &[&user_id],
        )
        .await
        .map_err(database_error)?;
    let Some(factor) = factor else {
        return Ok(SecondFactorOutcome::NotEnrolled);
    };
    if let Some(step) = totp_step(&factor, user_id, &attempt.code, keyring)? {
        transaction
            .execute(
                "UPDATE auth_second_factors SET last_used_step = $2 WHERE user_id = $1",
                &[&user_id, &step],
            )
            .await
            .map_err(database_error)?;
        return Ok(SecondFactorOutcome::Accepted);
    }
    let Some(digest) = &attempt.recovery_digest else {
        return Ok(SecondFactorOutcome::Rejected);
    };
    validate_digest(digest)?;
    let used = transaction
        .execute(
            "UPDATE auth_recovery_codes SET used_at = now()
             WHERE user_id = $1 AND code_digest = $2 AND used_at IS NULL",
            &[&user_id, digest],
        )
        .await
        .map_err(database_error)?;
    Ok(if used == 1 {
        SecondFactorOutcome::Accepted
    } else {
        SecondFactorOutcome::Rejected
    })
}

fn totp_step(
    factor: &Row,
    user_id: i32,
    code: &str,
    keyring: &SecretKeyring,
) -> Result<Option<i64>, AuthSessionError> {
    let sealed = SealedSecret {
        key_id: factor.get("secret_key_id"),
        nonce: factor.get("secret_nonce"),
        ciphertext: factor.get("secret_ciphertext"),
    };
    // Without the key no code can be judged, which is an outage and not a
    // wrong code.
    let secret = keyring
        .open(&second_factor_owner(&user_id.to_string()), &sealed)
        .map_err(AuthSessionError::Database)?;
    Ok(matching_totp_step(
        &secret,
        code,
        factor.get("now_unix"),
        factor.get("last_used_step"),
    ))
}

async fn replace_recovery_codes(
    transaction: &Transaction<'_>,
    user_id: i32,
    digests: &[Vec<u8>],
) -> Result<(), AuthSessionError> {
    for digest in digests {
        validate_digest(digest)?;
    }
    transaction
        .execute(
            "DELETE FROM auth_recovery_codes WHERE user_id = $1",
            &[&user_id],
        )
        .await
        .map_err(database_error)?;
    transaction
        .execute(
            "INSERT INTO auth_recovery_codes (user_id, code_digest)
             SELECT $1, digest FROM unnest($2::BYTEA[]) AS digest",
            &[&user_id, &digests],
        )
        .await
        .map_err(database_error)?;
    Ok(())
}
