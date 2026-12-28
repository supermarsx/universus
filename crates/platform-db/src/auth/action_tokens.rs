//! Emailed single-use tokens and the account changes they authorise.
//!
//! Every message is queued in the transaction of its cause. The outbox row
//! holds no address and no token: its `payload_identity` is
//! `security_event:<event_id>`, which names the row in `auth_action_tokens` for
//! messages with a link.

use deadpool_postgres::Transaction;
use platform_auth::ActionTokenSeed;
use rand::RngCore;

use super::sessions::locked_principal;
use super::types::{
    database_error, parse_account_id, validate_digest, AuthPrincipal, AuthSessionError,
    AuthSessionIssue,
};
use crate::{normalize_account_email, CommunicationEvidenceKey, Database};

pub const PASSWORD_RESET_SECONDS: i64 = 3_600;
pub const EMAIL_VERIFICATION_SECONDS: i64 = 86_400;
pub const EMAIL_CHANGE_SECONDS: i64 = 86_400;
pub const EMAIL_CHANGE_UNDO_SECONDS: i64 = 604_800;

/// Longest lifetime the communications schema accepts for a verified contact.
const VERIFIED_CONTACT_SECONDS: i64 = 31_536_000;
const MAIL_ACTOR: &str = "service:app-api-gateway";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuthActionPurpose {
    EmailLogin,
    PasswordReset,
    EmailVerification,
    EmailChange,
    EmailChangeUndo,
}

impl AuthActionPurpose {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::EmailLogin => "email_login",
            Self::PasswordReset => "password_reset",
            Self::EmailVerification => "email_verification",
            Self::EmailChange => "email_change",
            Self::EmailChangeUndo => "email_change_undo",
        }
    }

    fn template(self) -> &'static str {
        match self {
            Self::EmailVerification => "account_verification",
            other => other.as_str(),
        }
    }

    fn lifetime_seconds(self) -> i64 {
        match self {
            Self::EmailLogin => 600,
            Self::PasswordReset => PASSWORD_RESET_SECONDS,
            Self::EmailVerification => EMAIL_VERIFICATION_SECONDS,
            Self::EmailChange => EMAIL_CHANGE_SECONDS,
            Self::EmailChangeUndo => EMAIL_CHANGE_UNDO_SECONDS,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuthPasswordChange {
    pub account_id: String,
    pub session_id: String,
    /// The hash the current password was checked against.
    pub checked_password_hash: String,
    pub new_password_hash: String,
    pub replacement_session_id: String,
    pub replacement_family_id: String,
    pub replacement_refresh_digest: Vec<u8>,
}

struct TokenOwner {
    user_id: i32,
    universe_id: i64,
    current_email: String,
    target_email: String,
}

/// Account and address of an emailed link.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuthActionTokenSubject {
    pub universe_id: i64,
    pub user_id: i32,
    pub target_email: String,
}

impl Database {
    /// Queues a reset link if the address belongs to a usable account. The
    /// caller learns nothing about that, so that it cannot tell anybody.
    pub async fn request_password_reset(
        &self,
        email: &str,
        seed: &ActionTokenSeed,
        key: &CommunicationEvidenceKey,
    ) -> Result<(), AuthSessionError> {
        let mut client = self.auth_client().await?;
        let transaction = client.transaction().await.map_err(database_error)?;
        let account = transaction
            .query_opt(
                "SELECT id, universe_id, email FROM users
                 WHERE LOWER(BTRIM(email)) = $1 AND universe_id IS NOT NULL AND season_owner_id IS NULL
                   AND NOT is_banned AND NOT privacy_erasure_pending
                   AND privacy_erased_at IS NULL
                 FOR UPDATE",
                &[&normalize_account_email(email)],
            )
            .await
            .map_err(database_error)?;
        if let Some(account) = account {
            issue_token(
                &transaction,
                AuthActionPurpose::PasswordReset,
                seed,
                account.get("universe_id"),
                account.get("id"),
                &account.get::<_, String>("email"),
                key,
            )
            .await?;
        }
        transaction.commit().await.map_err(database_error)
    }

    /// Whether a token could be used now. It may still lose a race later.
    pub async fn auth_action_token_is_open(
        &self,
        purpose: AuthActionPurpose,
        token_digest: &[u8],
    ) -> Result<bool, AuthSessionError> {
        validate_digest(token_digest)?;
        let client = self.auth_client().await?;
        Ok(client
            .query_opt(
                "SELECT 1 FROM auth_action_tokens
                 WHERE token_digest = $1 AND purpose = $2 AND consumed_at IS NULL
                   AND revoked_at IS NULL AND expires_at > now()",
                &[&token_digest, &purpose.as_str()],
            )
            .await
            .map_err(database_error)?
            .is_some())
    }

    /// Whose link this is and which address it is about, also if it cannot be
    /// used any more.
    pub async fn auth_action_token_subject(
        &self,
        purpose: AuthActionPurpose,
        token_digest: &[u8],
    ) -> Result<Option<AuthActionTokenSubject>, AuthSessionError> {
        validate_digest(token_digest)?;
        let client = self.auth_client().await?;
        Ok(client
            .query_opt(
                "SELECT universe_id, user_id, target_email FROM auth_action_tokens
                 WHERE token_digest = $1 AND purpose = $2",
                &[&token_digest, &purpose.as_str()],
            )
            .await
            .map_err(database_error)?
            .map(|row| AuthActionTokenSubject {
                universe_id: row.get("universe_id"),
                user_id: row.get("user_id"),
                target_email: row.get("target_email"),
            }))
    }

    /// Sets a new password with an emailed token and ends every session.
    /// Returns the account's address.
    pub async fn complete_password_reset(
        &self,
        token_digest: &[u8],
        new_password_hash: &str,
        key: &CommunicationEvidenceKey,
    ) -> Result<String, AuthSessionError> {
        let mut client = self.auth_client().await?;
        let transaction = client.transaction().await.map_err(database_error)?;
        let owner =
            consume_token(&transaction, AuthActionPurpose::PasswordReset, token_digest).await?;
        set_password(&transaction, &owner, new_password_hash, key).await?;
        transaction.commit().await.map_err(database_error)?;
        Ok(owner.current_email)
    }

    /// Changes the password and ends every session. The session that asked is
    /// replaced by a new one, whose ids the caller supplies.
    pub async fn change_account_password(
        &self,
        input: AuthPasswordChange,
        key: &CommunicationEvidenceKey,
    ) -> Result<AuthSessionIssue, AuthSessionError> {
        validate_digest(&input.replacement_refresh_digest)?;
        let user_id = parse_account_id(&input.account_id)?;
        let mut client = self.auth_client().await?;
        let transaction = client.transaction().await.map_err(database_error)?;
        let before = locked_principal(&transaction, user_id).await?;
        let usable = transaction
            .query_opt(
                "SELECT 1 FROM users JOIN auth_sessions AS session ON session.user_id = users.id
                 WHERE users.id = $1 AND users.season_owner_id IS NULL AND users.password_hash = $2 AND NOT users.is_banned
                   AND session.session_id = $3 AND session.revoked_at IS NULL
                   AND session.expires_at > now()",
                &[&user_id, &input.checked_password_hash, &input.session_id],
            )
            .await
            .map_err(database_error)?;
        if usable.is_none() {
            return Err(AuthSessionError::InvalidToken);
        }
        let owner = TokenOwner {
            user_id,
            universe_id: before.universe_id,
            current_email: before.email.clone(),
            target_email: before.email,
        };
        set_password(&transaction, &owner, &input.new_password_hash, key).await?;

        // The change raised the epoch, which ended the old session as well.
        let principal: AuthPrincipal = locked_principal(&transaction, user_id).await?;
        let expires_at_unix = transaction
            .query_one(
                "INSERT INTO auth_sessions (
                    session_id, family_id, user_id, universe_id, auth_epoch_at_issue,
                    device_label, ip_digest, user_agent_digest, expires_at,
                    authenticated_at, second_factor_at, client_network
                 ) SELECT $1, $2, user_id, universe_id, $3, device_label, ip_digest,
                          user_agent_digest, expires_at, now(), second_factor_at, client_network
                   FROM auth_sessions WHERE session_id = $4
                 RETURNING EXTRACT(EPOCH FROM expires_at)::BIGINT AS expires_at_unix",
                &[
                    &input.replacement_session_id,
                    &input.replacement_family_id,
                    &principal.auth_epoch,
                    &input.session_id,
                ],
            )
            .await
            .map_err(database_error)?
            .get("expires_at_unix");
        transaction
            .execute(
                "INSERT INTO auth_refresh_tokens (token_digest, session_id, generation, expires_at)
                 SELECT $1, $2, 0, expires_at FROM auth_sessions WHERE session_id = $2",
                &[
                    &input.replacement_refresh_digest,
                    &input.replacement_session_id,
                ],
            )
            .await
            .map_err(database_error)?;
        transaction.commit().await.map_err(database_error)?;
        Ok(AuthSessionIssue {
            principal,
            session_id: input.replacement_session_id,
            family_id: input.replacement_family_id,
            expires_at_unix,
        })
    }

    /// Queues a verification link. `false` if the address is verified already.
    pub async fn request_email_verification(
        &self,
        account_id: &str,
        seed: &ActionTokenSeed,
        key: &CommunicationEvidenceKey,
    ) -> Result<bool, AuthSessionError> {
        let user_id = parse_account_id(account_id)?;
        let mut client = self.auth_client().await?;
        let transaction = client.transaction().await.map_err(database_error)?;
        let account = transaction
            .query_opt(
                "SELECT universe_id, email FROM users
                 WHERE id = $1 AND NOT email_verified AND season_owner_id IS NULL FOR UPDATE",
                &[&user_id],
            )
            .await
            .map_err(database_error)?;
        let Some(account) = account else {
            return Ok(false);
        };
        issue_token(
            &transaction,
            AuthActionPurpose::EmailVerification,
            seed,
            account.get("universe_id"),
            user_id,
            &account.get::<_, String>("email"),
            key,
        )
        .await?;
        transaction.commit().await.map_err(database_error)?;
        Ok(true)
    }

    pub async fn confirm_email_verification(
        &self,
        token_digest: &[u8],
        key: &CommunicationEvidenceKey,
    ) -> Result<(), AuthSessionError> {
        let mut client = self.auth_client().await?;
        let transaction = client.transaction().await.map_err(database_error)?;
        let owner = consume_token(
            &transaction,
            AuthActionPurpose::EmailVerification,
            token_digest,
        )
        .await?;
        let email = &owner.current_email;
        mark_email_verified(&transaction, &owner, email, key, BY_LINK).await?;
        transaction.commit().await.map_err(database_error)
    }

    /// Queues a confirmation link to the new address, unless another account
    /// has or may reclaim it. The caller is not told which happened.
    pub async fn request_email_change(
        &self,
        account_id: &str,
        new_email: &str,
        seed: &ActionTokenSeed,
        key: &CommunicationEvidenceKey,
    ) -> Result<(), AuthSessionError> {
        let user_id = parse_account_id(account_id)?;
        let new_email = normalize_account_email(new_email);
        let mut client = self.auth_client().await?;
        let transaction = client.transaction().await.map_err(database_error)?;
        let account = locked_principal(&transaction, user_id).await?;
        if !email_taken(&transaction, &new_email, Some(user_id)).await? {
            issue_token(
                &transaction,
                AuthActionPurpose::EmailChange,
                seed,
                account.universe_id,
                user_id,
                &new_email,
                key,
            )
            .await?;
        }
        transaction.commit().await.map_err(database_error)
    }

    /// Moves the account to the confirmed address, ends every session and
    /// tells the old address how to undo it.
    pub async fn confirm_email_change(
        &self,
        token_digest: &[u8],
        undo: &ActionTokenSeed,
        key: &CommunicationEvidenceKey,
    ) -> Result<(), AuthSessionError> {
        let mut client = self.auth_client().await?;
        let transaction = client.transaction().await.map_err(database_error)?;
        let owner =
            consume_token(&transaction, AuthActionPurpose::EmailChange, token_digest).await?;
        replace_email(&transaction, &owner, "player_email_change", key).await?;
        issue_token(
            &transaction,
            AuthActionPurpose::EmailChangeUndo,
            undo,
            owner.universe_id,
            owner.user_id,
            &owner.current_email,
            key,
        )
        .await?;
        transaction.commit().await.map_err(database_error)
    }

    /// Restores the address an undo link was sent to and ends every session.
    pub async fn undo_email_change(
        &self,
        token_digest: &[u8],
        key: &CommunicationEvidenceKey,
    ) -> Result<(), AuthSessionError> {
        let mut client = self.auth_client().await?;
        let transaction = client.transaction().await.map_err(database_error)?;
        let owner = consume_token(
            &transaction,
            AuthActionPurpose::EmailChangeUndo,
            token_digest,
        )
        .await?;
        replace_email(&transaction, &owner, "player_email_change_undo", key).await?;
        transaction.commit().await.map_err(database_error)
    }

    /// Whether another account can still reclaim an address through an undo
    /// link. Registration must not hand it out in the meantime.
    pub async fn account_email_is_reserved(&self, email: &str) -> Result<bool, AuthSessionError> {
        let client = self.auth_client().await?;
        Ok(client
            .query_opt(
                "SELECT 1 FROM auth_action_tokens
                 WHERE purpose = 'email_change_undo' AND LOWER(BTRIM(target_email)) = $1
                   AND consumed_at IS NULL AND revoked_at IS NULL AND expires_at > now()
                 LIMIT 1",
                &[&normalize_account_email(email)],
            )
            .await
            .map_err(database_error)?
            .is_some())
    }

    pub(crate) async fn auth_client(&self) -> Result<deadpool_postgres::Client, AuthSessionError> {
        self.pool
            .get()
            .await
            .map_err(|error| AuthSessionError::Database(error.to_string()))
    }
}

/// Replaces earlier tokens of the same purpose, so only the newest link works.
/// Undo links stay: each belongs to an address that lost the account.
pub(super) async fn issue_token(
    transaction: &Transaction<'_>,
    purpose: AuthActionPurpose,
    seed: &ActionTokenSeed,
    universe_id: i64,
    user_id: i32,
    target_email: &str,
    key: &CommunicationEvidenceKey,
) -> Result<(), AuthSessionError> {
    if purpose != AuthActionPurpose::EmailChangeUndo {
        transaction
            .execute(
                "UPDATE auth_action_tokens SET revoked_at = now()
                 WHERE user_id = $1 AND purpose = $2
                   AND consumed_at IS NULL AND revoked_at IS NULL",
                &[&user_id, &purpose.as_str()],
            )
            .await
            .map_err(database_error)?;
    }
    transaction
        .execute(
            "INSERT INTO auth_action_tokens (
                event_id, token_digest, purpose, universe_id, user_id, target_email, expires_at
             ) VALUES ($1, $2, $3, $4, $5, $6, now() + ($7::BIGINT * interval '1 second'))",
            &[
                &seed.event_id,
                &seed.token_digest,
                &purpose.as_str(),
                &universe_id,
                &user_id,
                &target_email,
                &purpose.lifetime_seconds(),
            ],
        )
        .await
        .map_err(database_error)?;
    queue_mail(
        transaction,
        universe_id,
        user_id,
        purpose.template(),
        &seed.event_id,
        key,
    )
    .await
}

/// Locks the account before the token, in the order in which tokens are issued.
async fn consume_token(
    transaction: &Transaction<'_>,
    purpose: AuthActionPurpose,
    token_digest: &[u8],
) -> Result<TokenOwner, AuthSessionError> {
    validate_digest(token_digest)?;
    let account = transaction
        .query_opt(
            "SELECT id, universe_id, email FROM users
             WHERE season_owner_id IS NULL AND id = (SELECT user_id FROM auth_action_tokens WHERE token_digest = $1)
               AND NOT is_banned AND NOT privacy_erasure_pending
               AND privacy_erased_at IS NULL
             FOR UPDATE",
            &[&token_digest],
        )
        .await
        .map_err(database_error)?
        .ok_or(AuthSessionError::InvalidToken)?;
    let token = transaction
        .query_opt(
            "UPDATE auth_action_tokens SET consumed_at = now()
             WHERE token_digest = $1 AND purpose = $2 AND user_id = $3
               AND consumed_at IS NULL AND revoked_at IS NULL AND expires_at > now()
             RETURNING target_email",
            &[
                &token_digest,
                &purpose.as_str(),
                &account.get::<_, i32>("id"),
            ],
        )
        .await
        .map_err(database_error)?
        .ok_or(AuthSessionError::InvalidToken)?;
    Ok(TokenOwner {
        user_id: account.get("id"),
        universe_id: account.get("universe_id"),
        current_email: account.get("email"),
        target_email: token.get("target_email"),
    })
}

/// Changing the hash raises `auth_epoch`, which ends every session.
async fn set_password(
    transaction: &Transaction<'_>,
    owner: &TokenOwner,
    new_password_hash: &str,
    key: &CommunicationEvidenceKey,
) -> Result<(), AuthSessionError> {
    transaction
        .execute(
            "UPDATE users SET password_hash = $2, password_change_required = FALSE, staff_reset_pending_at = NULL WHERE id = $1",
            &[&owner.user_id, &new_password_hash],
        )
        .await
        .map_err(database_error)?;
    revoke_open_tokens(transaction, owner.user_id).await?;
    queue_notice(
        transaction,
        owner.universe_id,
        owner.user_id,
        "password_changed",
        key,
    )
    .await
}

/// Ends links that whoever used the account before may have asked for.
async fn revoke_open_tokens(
    transaction: &Transaction<'_>,
    user_id: i32,
) -> Result<(), AuthSessionError> {
    transaction
        .execute(
            "UPDATE auth_action_tokens SET revoked_at = now()
             WHERE user_id = $1 AND purpose IN ('password_reset', 'email_change')
               AND consumed_at IS NULL AND revoked_at IS NULL",
            &[&user_id],
        )
        .await
        .map_err(database_error)?;
    Ok(())
}

async fn replace_email(
    transaction: &Transaction<'_>,
    owner: &TokenOwner,
    reason: &str,
    key: &CommunicationEvidenceKey,
) -> Result<(), AuthSessionError> {
    if email_taken(transaction, &owner.target_email, Some(owner.user_id)).await? {
        return Err(AuthSessionError::InvalidToken);
    }
    let actor: String = actor_hmac(key).iter().map(|b| format!("{b:02x}")).collect();
    transaction
        .execute(
            "SELECT set_config('app.communication_actor_subject_hmac', $1, TRUE),
                    set_config('app.communication_change_reason', $2, TRUE)",
            &[&actor, &reason],
        )
        .await
        .map_err(database_error)?;
    transaction
        .execute(
            "UPDATE users SET email = $2 WHERE id = $1",
            &[&owner.user_id, &owner.target_email],
        )
        .await
        .map_err(|error| {
            // Somebody registered the address since the check above.
            if error.code() == Some(&tokio_postgres::error::SqlState::UNIQUE_VIOLATION) {
                AuthSessionError::InvalidToken
            } else {
                database_error(error)
            }
        })?;
    revoke_open_tokens(transaction, owner.user_id).await?;
    transaction
        .execute(
            "UPDATE auth_action_tokens SET revoked_at = now()
             WHERE user_id = $1 AND purpose = 'email_verification'
               AND consumed_at IS NULL AND revoked_at IS NULL",
            &[&owner.user_id],
        )
        .await
        .map_err(database_error)?;
    // The link that brought us here was delivered to this address.
    mark_email_verified(transaction, owner, &owner.target_email, key, BY_LINK).await
}

async fn email_taken(
    transaction: &Transaction<'_>,
    email: &str,
    except_user: Option<i32>,
) -> Result<bool, AuthSessionError> {
    Ok(transaction
        .query_one(
            "SELECT EXISTS (SELECT 1 FROM users
                            WHERE LOWER(BTRIM(email)) = $1 AND id IS DISTINCT FROM $2)
                 OR EXISTS (SELECT 1 FROM auth_action_tokens
                            WHERE purpose = 'email_change_undo'
                              AND LOWER(BTRIM(target_email)) = $1
                              AND user_id IS DISTINCT FROM $2
                              AND consumed_at IS NULL AND revoked_at IS NULL
                              AND expires_at > now()) AS taken",
            &[&normalize_account_email(email), &except_user],
        )
        .await
        .map_err(database_error)?
        .get("taken"))
}

/// How an address was checked, as the evidence names it.
pub(crate) const BY_LINK: &str = "email_link";
pub(crate) const BY_HOST: &str = "host_command";

/// For an account whose provider has checked its address, or the person at the
/// server.
pub(crate) async fn mark_address_verified(
    transaction: &tokio_postgres::Transaction<'_>,
    universe_id: i64,
    user_id: i32,
    email: &str,
    key: &CommunicationEvidenceKey,
    how: &'static str,
) -> Result<(), AuthSessionError> {
    let owner = TokenOwner {
        user_id,
        universe_id,
        current_email: email.to_string(),
        target_email: email.to_string(),
    };
    mark_email_verified(transaction, &owner, email, key, how).await
}

/// Marks the address as verified and records the evidence that
/// `resolve_verified_communication_contact` requires before it delivers.
async fn mark_email_verified(
    transaction: &tokio_postgres::Transaction<'_>,
    owner: &TokenOwner,
    email: &str,
    key: &CommunicationEvidenceKey,
    how: &'static str,
) -> Result<(), AuthSessionError> {
    transaction
        .execute(
            "UPDATE users SET email_verified = TRUE, email_verified_at = now() WHERE id = $1",
            &[&owner.user_id],
        )
        .await
        .map_err(database_error)?;
    let version: i64 = transaction
        .query_one(
            "INSERT INTO communication_contact_versions (universe_id, user_id, channel)
             VALUES ($1, $2, 'email')
             ON CONFLICT (universe_id, user_id, channel) DO UPDATE
             SET version = communication_contact_versions.version + 1, updated_at = now()
             RETURNING version",
            &[&owner.universe_id, &owner.user_id],
        )
        .await
        .map_err(database_error)?
        .get("version");
    let digest = key.evidence_hmac("communication.destination", email);
    transaction
        .execute(
            "INSERT INTO communication_verified_contacts (
                universe_id, user_id, channel, destination_hmac, destination_masked,
                verification_method, expires_at, retention_until, version
             ) VALUES ($1, $2, 'email', $3, $4, $7,
                now() + ($5::BIGINT * interval '1 second'),
                now() + ($5::BIGINT * interval '1 second') + interval '90 days', $6)
             ON CONFLICT (universe_id, user_id, channel) DO UPDATE
             SET destination_hmac = EXCLUDED.destination_hmac,
                 destination_masked = EXCLUDED.destination_masked,
                 verification_method = EXCLUDED.verification_method,
                 verified_at = now(), expires_at = EXCLUDED.expires_at,
                 revoked_at = NULL, version = EXCLUDED.version,
                 retention_until = EXCLUDED.retention_until",
            &[
                &owner.universe_id,
                &owner.user_id,
                &&digest[..],
                &mask_email(email),
                &VERIFIED_CONTACT_SECONDS,
                &version,
                &how,
            ],
        )
        .await
        .map_err(database_error)?;
    transaction
        .execute(
            "INSERT INTO communication_control_events (
                universe_id, user_id, control_type, channel, action, reason_code,
                control_version, actor_subject_hmac
             ) VALUES ($1, $2, 'verified_contact', 'email', 'verified', $5, $3, $4)",
            &[
                &owner.universe_id,
                &owner.user_id,
                &version,
                &&actor_hmac(key)[..],
                &format!("{how}_used"),
            ],
        )
        .await
        .map_err(database_error)?;
    Ok(())
}

/// Queues a message without a link, for the account's verified address.
pub(crate) async fn queue_notice(
    transaction: &Transaction<'_>,
    universe_id: i64,
    user_id: i32,
    template: &str,
    key: &CommunicationEvidenceKey,
) -> Result<(), AuthSessionError> {
    let mut random = [0_u8; 32];
    rand::rngs::OsRng.fill_bytes(&mut random);
    let event_id: String = random.iter().map(|byte| format!("{byte:02x}")).collect();
    queue_mail(transaction, universe_id, user_id, template, &event_id, key).await
}

async fn queue_mail(
    transaction: &Transaction<'_>,
    universe_id: i64,
    user_id: i32,
    template: &str,
    event_id: &str,
    key: &CommunicationEvidenceKey,
) -> Result<(), AuthSessionError> {
    transaction
        .execute(
            "WITH queued AS (
                INSERT INTO communication_outbox (
                    universe_id, user_id, channel, category, template_key,
                    payload_identity, idempotency_key
                ) VALUES ($1, $2, 'email', 'security', $3, $4, $5)
                RETURNING id, universe_id, channel, category, state, attempts
             )
             INSERT INTO communication_outbox_events (
                outbox_id, universe_id, channel, category, event_type, state, attempt,
                actor_subject_hmac
             ) SELECT id, universe_id, channel, category, 'enqueued', state, attempts, $6
               FROM queued",
            &[
                &universe_id,
                &user_id,
                &template,
                &format!("security_event:{event_id}"),
                &format!("auth.{template}.{event_id}"),
                &&actor_hmac(key)[..],
            ],
        )
        .await
        .map_err(database_error)?;
    Ok(())
}

fn actor_hmac(key: &CommunicationEvidenceKey) -> [u8; 32] {
    key.evidence_hmac("communication.actor", MAIL_ACTOR)
}

/// `p***@e***.c***`, the form `communication.rs` stores.
pub(crate) fn mask_email(email: &str) -> String {
    let first = |text: &str| {
        text.chars()
            .next()
            .map_or_else(|| "***".to_string(), |character| format!("{character}***"))
    };
    let (local, domain) = email.split_once('@').unwrap_or((email, ""));
    let domain: Vec<String> = domain.split('.').map(first).collect();
    format!("{}@{}", first(local), domain.join("."))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn masked_addresses_keep_only_initials() {
        assert_eq!(mask_email("person@mail.example"), "p***@m***.e***");
        assert_eq!(mask_email("x@a.b"), "x***@a***.b***");
    }
}

impl Database {
    /// Only the dispatcher can mint a link. Lock and consume the request
    /// together with the normal token and outbox write, even on retries.
    pub async fn dispatch_staff_resets(
        &self,
        actor: &crate::CommunicationActor,
        tokens: &platform_auth::ActionTokenKey,
        key: &CommunicationEvidenceKey,
    ) -> Result<(), AuthSessionError> {
        actor
            .require_scope(crate::COMMUNICATION_SCOPE_DISPATCH)
            .map_err(|_| AuthSessionError::InvalidInput)?;
        let mut client = self.auth_client().await?;
        let tx = client.transaction().await.map_err(database_error)?;
        let rows = tx.query(
            "SELECT id, universe_id, email::TEXT,
                    staff_reset_pending_at > now() - interval '1 hour' AND email_verified
                    AND NOT is_bot AND season_owner_id IS NULL AND deleted_at IS NULL
                    AND privacy_erased_at IS NULL AND NOT privacy_erasure_pending
                    AND NOT privacy_restriction_active AND account_status IS DISTINCT FROM 'deleted' AS valid
             FROM users WHERE staff_reset_pending_at IS NOT NULL AND universe_id IS NOT NULL
               AND ($1::BIGINT IS NULL OR universe_id = $1)
             ORDER BY staff_reset_pending_at, id LIMIT 16 FOR UPDATE SKIP LOCKED",
            &[&actor.delivery_universe()]).await.map_err(database_error)?;
        for row in rows {
            let uid: i32 = row.get("id");
            let universe: i64 = row.get("universe_id");
            actor
                .require_universe(universe)
                .map_err(|_| AuthSessionError::InvalidInput)?;
            if row.get::<_, Option<bool>>("valid") == Some(true) {
                let purpose = AuthActionPurpose::PasswordReset;
                issue_token(
                    &tx,
                    purpose,
                    &tokens.generate(purpose.as_str()),
                    universe,
                    uid,
                    &row.get::<_, String>("email"),
                    key,
                )
                .await?;
            }
            tx.execute(
                "UPDATE users SET staff_reset_pending_at=NULL WHERE id=$1",
                &[&uid],
            )
            .await
            .map_err(database_error)?;
        }
        tx.commit().await.map_err(database_error)
    }
}
