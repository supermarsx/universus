//! Passkeys supplement a confirmed TOTP enrollment. The gateway owns WebAuthn
//! verification. Public credential state and ceremony state never enter logs.

use deadpool_postgres::Transaction;
use serde_json::Value;

use super::types::{database_error, parse_account_id, AuthSessionError as Error};
use crate::Database;

pub struct PasskeyRow {
    pub id: String,
    pub name: String,
    pub credential: Value,
}

fn valid_id(id: &str, max_len: usize) -> bool {
    (1..=max_len).contains(&id.len())
        && id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'))
}

fn validate_challenge(id: &str, kind: &str) -> Result<(), Error> {
    if !valid_id(id, 128) || !matches!(kind, "login" | "register") {
        return Err(Error::InvalidInput);
    }
    Ok(())
}

// The same lock order as TOTP reset. Locking the factor before counting also
// bounds concurrent additions. The marker is internal, never a browser token.
async fn enrolled(tx: &Transaction<'_>, user: i32) -> Result<Option<(i64, String)>, Error> {
    let Some(account) = tx
        .query_opt(
            "SELECT auth_epoch FROM users WHERE id = $1 AND season_owner_id IS NULL AND NOT is_banned
         AND NOT privacy_erasure_pending AND privacy_erased_at IS NULL
         AND universe_id IS NOT NULL FOR SHARE",
            &[&user],
        )
        .await
        .map_err(database_error)?
    else {
        return Ok(None);
    };
    let epoch = account.get::<_, i64>(0);
    let factor = tx
        .query_opt(
            "SELECT EXTRACT(EPOCH FROM confirmed_at)::TEXT, encode(secret_nonce, 'hex')
         FROM auth_second_factors WHERE user_id = $1 AND confirmed_at IS NOT NULL FOR UPDATE",
            &[&user],
        )
        .await
        .map_err(database_error)?;
    Ok(factor.map(|r| {
        (
            epoch,
            format!(
                "{user}:{epoch}:{}:{}",
                r.get::<_, String>(0),
                r.get::<_, String>(1)
            ),
        )
    }))
}

impl Database {
    pub async fn passkeys(&self, account_id: &str) -> Result<Vec<PasskeyRow>, Error> {
        let user = parse_account_id(account_id)?;
        let rows = self
            .auth_client()
            .await?
            .query(
                "SELECT p.credential_id, p.name, p.credential
             FROM auth_passkeys p JOIN auth_second_factors f USING (user_id)
             WHERE p.user_id = $1 AND f.confirmed_at IS NOT NULL
             ORDER BY p.created_at, p.credential_id",
                &[&user],
            )
            .await
            .map_err(database_error)?;
        Ok(rows
            .into_iter()
            .map(|r| PasskeyRow {
                id: r.get(0),
                name: r.get(1),
                credential: r.get(2),
            })
            .collect())
    }

    /// The caller passes the enrollment marker from take_passkey_challenge.
    /// A reset between consuming the challenge and verification voids the result.
    pub async fn save_passkey(
        &self,
        account_id: &str,
        id: &str,
        name: &str,
        credential: &Value,
        enrollment_id: &str,
    ) -> Result<bool, Error> {
        let user = parse_account_id(account_id)?;
        if !valid_id(id, 2048)
            || !(1..=64).contains(&name.chars().count())
            || name.trim() != name
            || name.chars().any(char::is_control)
            || !credential.is_object()
        {
            return Err(Error::InvalidInput);
        }
        let mut client = self.auth_client().await?;
        let tx = client.transaction().await.map_err(database_error)?;
        let Some((_, marker)) = enrolled(&tx, user).await? else {
            return Ok(false);
        };
        if marker != enrollment_id {
            return Ok(false);
        }
        let saved=tx.execute(
            "INSERT INTO auth_passkeys(user_id, credential_id, name, credential)
             SELECT $1::INTEGER, $2, $3, $4 WHERE (SELECT COUNT(*) FROM auth_passkeys WHERE user_id = $1) < 10
             ON CONFLICT (credential_id) DO NOTHING", &[&user,&id,&name,&credential]
        ).await.map_err(database_error)?;
        tx.commit().await.map_err(database_error)?;
        Ok(saved == 1)
    }

    /// Compare the complete state used by verification, including the counter.
    /// A competing assertion cannot overwrite an intervening update or removal.
    pub async fn update_passkey(
        &self,
        account_id: &str,
        id: &str,
        old: &Value,
        new: &Value,
    ) -> Result<bool, Error> {
        let user = parse_account_id(account_id)?;
        if !valid_id(id, 2048) || !old.is_object() || !new.is_object() {
            return Err(Error::InvalidInput);
        }
        let mut client = self.auth_client().await?;
        let tx = client.transaction().await.map_err(database_error)?;
        if enrolled(&tx, user).await?.is_none() {
            return Ok(false);
        }
        let updated = tx
            .execute(
                "UPDATE auth_passkeys SET credential = $4, last_used_at = clock_timestamp()
             WHERE user_id = $1 AND credential_id = $2 AND credential = $3",
                &[&user, &id, &old, &new],
            )
            .await
            .map_err(database_error)?;
        tx.commit().await.map_err(database_error)?;
        Ok(updated == 1)
    }

    pub async fn remove_passkey(&self, account_id: &str, id: &str) -> Result<bool, Error> {
        self.remove_site_passkey(account_id, id, None).await
    }

    pub async fn remove_site_passkey(
        &self,
        account_id: &str,
        id: &str,
        staff_origin: Option<&str>,
    ) -> Result<bool, Error> {
        let user = parse_account_id(account_id)?;
        if !valid_id(id, 2048) {
            return Err(Error::InvalidInput);
        }
        let mut client = self.auth_client().await?;
        let tx = client.transaction().await.map_err(database_error)?;
        if enrolled(&tx, user).await?.is_none() {
            return Ok(false);
        }
        let deleted = tx
            .execute(
                "DELETE FROM auth_passkeys WHERE user_id = $1 AND credential_id = $2
                 AND (credential ? 'staffPasskey') = ($3::text IS NOT NULL)
                 AND ($3::text IS NULL OR credential->>'origin'=$3)",
                &[&user, &id, &staff_origin],
            )
            .await
            .map_err(database_error)?;
        if deleted == 1 {
            // Login ceremonies include the previously allowed credential set.
            tx.execute(
                "DELETE FROM auth_passkey_challenges WHERE user_id = $1 AND kind = 'login'",
                &[&user],
            )
            .await
            .map_err(database_error)?;
        }
        tx.commit().await.map_err(database_error)?;
        Ok(deleted == 1)
    }

    /// Registration and removal require an activated staff session. A pending
    /// staff login is insufficient, even with its own recent TOTP proof.
    pub async fn staff_passkey_management(
        &self,
        account_id: &str,
        sid: &str,
    ) -> Result<bool, Error> {
        let user = parse_account_id(account_id)?;
        let row = self.auth_client().await?.query_one(
            "SELECT EXISTS (SELECT FROM staff_sessions s
                JOIN auth_second_factors f ON f.user_id = s.user_id
                JOIN staff_factor_approvals a ON a.user_id = s.user_id AND a.factor_confirmed_at = f.confirmed_at
                JOIN auth_sessions live ON live.session_id = s.session_id AND live.staff_site
                WHERE s.user_id = $1 AND s.session_id = $2 AND staff_session_is_open(s.session_id)
                  AND EXISTS (SELECT FROM staff_role_grants g WHERE g.user_id = s.user_id
                              AND (g.expires_at IS NULL OR g.expires_at > now())))",
            &[&user, &sid],
        ).await.map_err(database_error)?;
        Ok(row.get(0))
    }

    pub async fn save_passkey_challenge(
        &self,
        account_id: &str,
        id: &str,
        kind: &str,
        state: &Value,
    ) -> Result<bool, Error> {
        let user = parse_account_id(account_id)?;
        validate_challenge(id, kind)?;
        if !state.is_object() {
            return Err(Error::InvalidInput);
        }
        let mut client = self.auth_client().await?;
        let tx = client.transaction().await.map_err(database_error)?;
        let Some((epoch, _)) = enrolled(&tx, user).await? else {
            return Ok(false);
        };
        tx.execute(
            "DELETE FROM auth_passkey_challenges WHERE expires_at <= now()",
            &[],
        )
        .await
        .map_err(database_error)?;
        let saved=tx.execute(
            "INSERT INTO auth_passkey_challenges(user_id, challenge_id, kind, state, auth_epoch)
             SELECT $1::INTEGER, $2, $3::TEXT, $4, $5::BIGINT WHERE
             (SELECT COUNT(*) FROM auth_passkey_challenges
              WHERE user_id = $1 AND kind = $3 AND auth_epoch = $5) < 10
             ON CONFLICT (challenge_id) DO NOTHING", &[&user,&id,&kind,&state,&epoch]
        ).await.map_err(database_error)?;
        tx.commit().await.map_err(database_error)?;
        Ok(saved == 1)
    }

    /// Consume before verification. Even a failed assertion cannot be retried.
    pub async fn take_passkey_challenge(
        &self,
        account_id: &str,
        id: &str,
        kind: &str,
    ) -> Result<Option<(Value, String)>, Error> {
        let user = parse_account_id(account_id)?;
        validate_challenge(id, kind)?;
        let mut client = self.auth_client().await?;
        let tx = client.transaction().await.map_err(database_error)?;
        let Some((epoch, marker)) = enrolled(&tx, user).await? else {
            return Ok(None);
        };
        let taken=tx.query_opt(
            "DELETE FROM auth_passkey_challenges WHERE user_id = $1 AND challenge_id = $2 AND kind = $3
             RETURNING state, expires_at > clock_timestamp() AND auth_epoch = $4",
             &[&user,&id,&kind,&epoch]
        ).await.map_err(database_error)?;
        tx.commit().await.map_err(database_error)?;
        Ok(taken.filter(|r| r.get(1)).map(|r| (r.get(0), marker)))
    }
}
