//! One password-login challenge, redeemable either as a code or a link.
//! Neither form grants a session or updates TOTP, passkeys, or step-up proof.

use platform_auth::{refresh_token_digest, ActionTokenKey, ActionTokenSeed};
use subtle::ConstantTimeEq;

use super::action_tokens::{issue_token, AuthActionPurpose};
use crate::{CommunicationEvidenceKey, Database, DbResult};

/// The worker and verifier derive the same code. A distinct HMAC purpose keeps
/// the stored link digest useless for computing or testing candidate codes.
pub fn email_login_code(key: &ActionTokenKey, event: &str) -> String {
    let output = refresh_token_digest(&key.token("email_login_code", event));
    let value = u64::from_be_bytes(output[..8].try_into().unwrap()) % 100_000_000;
    format!("{value:08}")
}

fn user_id(account: &str) -> DbResult<i32> {
    account.parse().map_err(|_| "invalid account id".into())
}

fn db_error(error: impl std::fmt::Display) -> String {
    error.to_string()
}

impl Database {
    /// Read the opt-in independently of delivery eligibility. Temporary mail
    /// failures must never silently turn a protected login into password-only.
    pub async fn email_login_enabled(&self, account_id: &str) -> DbResult<bool> {
        let client = self.pool.get().await.map_err(db_error)?;
        let row = client
            .query_one(
                "SELECT EXISTS (SELECT FROM users WHERE id = $1 AND season_owner_id IS NULL AND email_login_enabled)",
                &[&user_id(account_id)?],
            )
            .await
            .map_err(db_error)?;
        Ok(row.get(0))
    }

    pub async fn email_login_allowed(&self, account_id: &str) -> DbResult<bool> {
        let client = self.pool.get().await.map_err(db_error)?;
        let row = client
            .query_one("SELECT EXISTS (SELECT FROM users WHERE id=$1 AND season_owner_id IS NULL AND email_login_allowed(id))", &[&user_id(account_id)?])
            .await
            .map_err(db_error)?;
        Ok(row.get(0))
    }

    pub async fn set_email_login_enabled(&self, account_id: &str, enabled: bool) -> DbResult<bool> {
        let client = self.pool.get().await.map_err(db_error)?;
        let changed = client
            .execute(
                "UPDATE users SET email_login_enabled = $2
             WHERE id = $1 AND season_owner_id IS NULL AND privacy_erased_at IS NULL AND (NOT $2 OR email_login_allowed(id))",
                &[&user_id(account_id)?, &enabled],
            )
            .await
            .map_err(db_error)?;
        Ok(changed == 1)
    }

    pub async fn issue_email_login(
        &self,
        account_id: &str,
        seed: &ActionTokenSeed,
        key: &CommunicationEvidenceKey,
    ) -> DbResult<bool> {
        self.issue_login_link(account_id, seed, key, None).await
    }

    pub async fn issue_staff_login_link(
        &self,
        account_id: &str,
        seed: &ActionTokenSeed,
        key: &CommunicationEvidenceKey,
        binding: &[u8],
    ) -> DbResult<bool> {
        self.issue_login_link(account_id, seed, key, Some(binding))
            .await
    }

    async fn issue_login_link(
        &self,
        account_id: &str,
        seed: &ActionTokenSeed,
        key: &CommunicationEvidenceKey,
        binding: Option<&[u8]>,
    ) -> DbResult<bool> {
        let user = user_id(account_id)?;
        let mut client = self.pool.get().await.map_err(db_error)?;
        let tx = client.transaction().await.map_err(db_error)?;
        let Some(account) = tx.query_opt(
            "SELECT universe_id, email FROM users WHERE id = $1 AND season_owner_id IS NULL AND (email_login_enabled OR $2) FOR UPDATE",
            &[&user, &binding.is_some()],
        ).await.map_err(db_error)? else { return Ok(false); };
        // A fresh snapshot after taking the lock sees any racing issuance.
        let ready: bool = tx
            .query_one(
                "SELECT (CASE WHEN $2 THEN staff_email_login_allowed($1) ELSE email_login_allowed($1) END) AND NOT EXISTS (
                 SELECT FROM auth_action_tokens WHERE user_id = $1 AND purpose = 'email_login'
                   AND created_at > now() - interval '60 seconds'
             )",
                &[&user, &binding.is_some()],
            )
            .await
            .map_err(db_error)?
            .get(0);
        if !ready {
            return Ok(false);
        }
        issue_token(
            &tx,
            AuthActionPurpose::EmailLogin,
            seed,
            account.get("universe_id"),
            user,
            account.get::<_, &str>("email"),
            key,
        )
        .await
        .map_err(|e| format!("{e:?}"))?;
        if let Some(binding) = binding {
            if tx.execute(
                "UPDATE auth_action_tokens SET staff_binding=$2 WHERE event_id=$1 AND purpose='email_login'",
                &[&seed.event_id, &binding],
            ).await.map_err(db_error)? != 1 {
                return Ok(false);
            }
        }
        tx.commit().await.map_err(db_error)?;
        Ok(true)
    }

    pub async fn consume_email_login(
        &self,
        account_id: &str,
        proof: &str,
        key: &ActionTokenKey,
    ) -> DbResult<bool> {
        self.verify_login_link(account_id, proof, key, None, true)
            .await
    }

    /// The preflight can only request a WebAuthn challenge. A successful
    /// second factor must be followed by atomic consumption before login.
    pub async fn verify_staff_login_link(
        &self,
        account_id: &str,
        proof: &str,
        key: &ActionTokenKey,
        binding: &[u8],
        consume: bool,
    ) -> DbResult<bool> {
        self.verify_login_link(account_id, proof, key, Some(binding), consume)
            .await
    }

    async fn verify_login_link(
        &self,
        account_id: &str,
        proof: &str,
        key: &ActionTokenKey,
        binding: Option<&[u8]>,
        consume: bool,
    ) -> DbResult<bool> {
        let user = user_id(account_id)?;
        let mut client = self.pool.get().await.map_err(db_error)?;
        let tx = client.transaction().await.map_err(db_error)?;
        let Some(account) = tx
            .query_opt(
                "SELECT email FROM users WHERE id = $1 AND season_owner_id IS NULL AND (email_login_enabled OR $2) FOR UPDATE",
                &[&user, &binding.is_some()],
            )
            .await
            .map_err(db_error)?
        else {
            return Ok(false);
        };
        let Some(token) = tx
            .query_opt(
                "SELECT event_id, token_digest FROM auth_action_tokens
             WHERE user_id = $1 AND purpose = 'email_login' AND target_email = $2
               AND staff_binding IS NOT DISTINCT FROM $3::BYTEA
               AND CASE WHEN staff_binding IS NOT NULL THEN staff_email_login_allowed($1)
                        ELSE email_login_allowed($1) END
               AND consumed_at IS NULL AND revoked_at IS NULL
               AND expires_at > clock_timestamp() AND login_failures < 5
             FOR UPDATE",
                &[&user, &account.get::<_, &str>(0), &binding],
            )
            .await
            .map_err(db_error)?
        else {
            return Ok(false);
        };
        let event: &str = token.get("event_id");
        let digest: &[u8] = token.get("token_digest");
        let matches = match proof.len() {
            8 => email_login_code(key, event)
                .as_bytes()
                .ct_eq(proof.as_bytes()),
            43 => digest.ct_eq(&refresh_token_digest(proof)),
            _ => 0u8.into(),
        };
        let success = bool::from(matches);
        if success && !consume {
            return Ok(true);
        }
        let changed = tx
            .execute(
                "UPDATE auth_action_tokens SET
                consumed_at = CASE WHEN $2 THEN clock_timestamp() END,
                login_failures = login_failures + CASE WHEN $2 THEN 0 ELSE 1 END,
                revoked_at = CASE WHEN NOT $2 AND login_failures >= 4 THEN clock_timestamp() END
             WHERE event_id = $1 AND expires_at > clock_timestamp()",
                &[&event, &success],
            )
            .await
            .map_err(db_error)?;
        tx.commit().await.map_err(db_error)?;
        Ok(success && changed == 1)
    }
}
