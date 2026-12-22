//! Sign-in through other sites: sign-ins under way, and who may sign in to
//! which account.
//!
//! Sign-ins under way and claims are in the directory, the links to accounts on
//! the shard of the account. An address from a provider never finds or links an
//! account.

use tokio_postgres::Transaction;

use crate::auth::{locked_principal, queue_notice};
use crate::rbac::remove_provider_roles;
use crate::{AuthSessionError, CommunicationEvidenceKey, Database, DbResult};

/// How long an identity stays claimed if whoever claimed it disappears. Longer
/// than a registration may take.
const CLAIM_SECONDS: i64 = 60;

/// The signed-in account that started, and its session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderFlowAccount {
    pub universe_id: i64,
    pub user_id: i32,
    pub session_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProviderFlowIntent {
    SignIn,
    /// Add the provider to this account.
    Link(ProviderFlowAccount),
    /// Prove again who is using this account, which has no password.
    Confirm(ProviderFlowAccount),
}

/// Who somebody is at a provider, as it said.
#[derive(Clone, PartialEq, Eq)]
pub struct ProviderPerson {
    pub issuer: String,
    pub subject: String,
    pub email: Option<String>,
    pub email_verified: bool,
    pub suggested_name: Option<String>,
    pub groups: Vec<String>,
}

impl std::fmt::Debug for ProviderPerson {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "ProviderPerson({})", self.issuer)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderFlow {
    pub provider: String,
    pub intent: ProviderFlowIntent,
    pub return_path: String,
    /// Known once the provider has answered.
    pub person: Option<ProviderPerson>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinkedProvider {
    pub provider: String,
    pub linked_at_unix: i64,
    pub last_used_at_unix: Option<i64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProviderLinkOutcome {
    Linked,
    /// It was linked to this account before.
    Already,
    /// It signs in to another account.
    OtherAccount,
    /// The account has another identity of this provider.
    ProviderInUse,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProviderUnlinkOutcome {
    Unlinked,
    NotLinked,
    /// Nobody could sign in to the account any more.
    LastWay,
}

/// Whether a stored hash can be signed in with. Accounts created through a
/// provider have none until the player sets a password; their value starts with
/// `!`, as that of erased accounts.
pub fn password_is_usable(password_hash: &str) -> bool {
    !password_hash.is_empty() && !password_hash.starts_with('!')
}

/// The stored value of an account without a password.
pub const NO_PASSWORD: &str = "!provider-only!";

const FLOW_COLUMNS: &str = "provider, intent, return_path, home_universe, account_number,
    session_id, issuer, subject, email, email_verified, suggested_name, provider_groups";

impl Database {
    /// Remembers a sign-in that is sent to a provider, for ten minutes.
    pub async fn start_provider_flow(
        &self,
        state_digest: &[u8],
        browser_digest: &[u8],
        flow: &ProviderFlow,
    ) -> DbResult<()> {
        let (intent, account) = match &flow.intent {
            ProviderFlowIntent::SignIn => ("sign_in", None),
            ProviderFlowIntent::Link(account) => ("link", Some(account)),
            ProviderFlowIntent::Confirm(account) => ("confirm", Some(account)),
        };
        let client = self.pool.get().await.map_err(|error| error.to_string())?;
        client
            .execute(
                "DELETE FROM auth_oauth_flows WHERE expires_at <= now()",
                &[],
            )
            .await
            .map_err(|error| error.to_string())?;
        client
            .execute(
                "INSERT INTO auth_oauth_flows (state_digest, browser_digest, provider, intent,
                    return_path, home_universe, account_number, session_id)
                 VALUES ($1, $2, $3, $4, $5, $6, $7, $8)",
                &[
                    &state_digest,
                    &browser_digest,
                    &flow.provider,
                    &intent,
                    &flow.return_path,
                    &account.map(|account| account.universe_id),
                    &account.map(|account| account.user_id),
                    &account.map(|account| account.session_id.as_str()),
                ],
            )
            .await
            .map_err(|error| error.to_string())?;
        Ok(())
    }

    /// Takes the answer to a sign-in from the browser that started it. Works
    /// once; another browser changes nothing.
    pub async fn claim_provider_flow(
        &self,
        state_digest: &[u8],
        browser_digest: &[u8],
        provider: &str,
    ) -> DbResult<Option<ProviderFlow>> {
        let client = self.pool.get().await.map_err(|error| error.to_string())?;
        client
            .query_opt(
                &format!(
                    "UPDATE auth_oauth_flows SET returned_at = now()
                     WHERE state_digest = $1 AND browser_digest = $2 AND provider = $3
                       AND returned_at IS NULL AND expires_at > now()
                     RETURNING {FLOW_COLUMNS}"
                ),
                &[&state_digest, &browser_digest, &provider],
            )
            .await
            .map(|row| row.map(|row| map_flow(&row)))
            .map_err(|error| error.to_string())
    }

    /// Keeps who it is while a second factor or a registration is missing.
    pub async fn identify_provider_flow(
        &self,
        browser_digest: &[u8],
        person: &ProviderPerson,
    ) -> DbResult<()> {
        let client = self.pool.get().await.map_err(|error| error.to_string())?;
        client
            .execute(
                "UPDATE auth_oauth_flows
                 SET issuer = $2, subject = $3, email = $4, email_verified = $5,
                     suggested_name = $6, provider_groups = $7
                 WHERE browser_digest = $1",
                &[
                    &browser_digest,
                    &person.issuer,
                    &person.subject,
                    &person.email,
                    &person.email_verified,
                    &person.suggested_name,
                    &person.groups,
                ],
            )
            .await
            .map_err(|error| error.to_string())?;
        Ok(())
    }

    /// The sign-in of a browser that waits for a code or a registration.
    pub async fn identified_provider_flow(
        &self,
        browser_digest: &[u8],
    ) -> DbResult<Option<ProviderFlow>> {
        let client = self.pool.get().await.map_err(|error| error.to_string())?;
        client
            .query_opt(
                &format!(
                    "SELECT {FLOW_COLUMNS} FROM auth_oauth_flows
                     WHERE browser_digest = $1 AND issuer IS NOT NULL AND expires_at > now()"
                ),
                &[&browser_digest],
            )
            .await
            .map(|row| row.map(|row| map_flow(&row)))
            .map_err(|error| error.to_string())
    }

    /// Forgets a sign-in. `false` if somebody else ended it before.
    pub async fn end_provider_flow(&self, browser_digest: &[u8]) -> DbResult<bool> {
        let client = self.pool.get().await.map_err(|error| error.to_string())?;
        client
            .execute(
                "DELETE FROM auth_oauth_flows WHERE browser_digest = $1",
                &[&browser_digest],
            )
            .await
            .map(|ended| ended == 1)
            .map_err(|error| error.to_string())
    }

    /// Reserves an identity on all shards while it is tied to an account.
    pub async fn claim_provider_identity(&self, digest: &[u8], token: &str) -> DbResult<bool> {
        let client = self.pool.get().await.map_err(|error| error.to_string())?;
        client
            .execute(
                "INSERT INTO auth_identity_claims (identity_digest, token, expires_at)
                 VALUES ($1, $2, now() + ($3::BIGINT * interval '1 second'))
                 ON CONFLICT (identity_digest) DO UPDATE
                 SET token = EXCLUDED.token, expires_at = EXCLUDED.expires_at
                 WHERE auth_identity_claims.expires_at <= now()",
                &[&digest, &token, &CLAIM_SECONDS],
            )
            .await
            .map(|claimed| claimed == 1)
            .map_err(|error| error.to_string())
    }

    pub async fn release_provider_identity(&self, digest: &[u8], token: &str) -> DbResult<()> {
        let client = self.pool.get().await.map_err(|error| error.to_string())?;
        client
            .execute(
                "DELETE FROM auth_identity_claims WHERE identity_digest = $1 AND token = $2",
                &[&digest, &token],
            )
            .await
            .map(|_| ())
            .map_err(|error| error.to_string())
    }

    /// The account on this shard that an identity signs in to.
    pub async fn provider_identity_account(
        &self,
        issuer: &str,
        subject: &str,
    ) -> DbResult<Option<String>> {
        let client = self.pool.get().await.map_err(|error| error.to_string())?;
        client
            .query_opt(
                "SELECT user_id::TEXT AS user_id FROM auth_external_identities
                 WHERE issuer = $1 AND subject = $2",
                &[&issuer, &subject],
            )
            .await
            .map(|row| row.map(|row| row.get("user_id")))
            .map_err(|error| error.to_string())
    }

    pub async fn record_provider_sign_in(&self, issuer: &str, subject: &str) -> DbResult<()> {
        let client = self.pool.get().await.map_err(|error| error.to_string())?;
        client
            .execute(
                "UPDATE auth_external_identities SET last_used_at = now()
                 WHERE issuer = $1 AND subject = $2",
                &[&issuer, &subject],
            )
            .await
            .map(|_| ())
            .map_err(|error| error.to_string())
    }

    pub async fn linked_providers(
        &self,
        user_id: i32,
    ) -> Result<Vec<LinkedProvider>, AuthSessionError> {
        let client = self.auth_client().await?;
        Ok(client
            .query(
                "SELECT provider, EXTRACT(EPOCH FROM linked_at)::BIGINT AS linked_at,
                        EXTRACT(EPOCH FROM last_used_at)::BIGINT AS last_used_at
                 FROM auth_external_identities WHERE user_id = $1 ORDER BY linked_at, id",
                &[&user_id],
            )
            .await?
            .iter()
            .map(|row| LinkedProvider {
                provider: row.get("provider"),
                linked_at_unix: row.get("linked_at"),
                last_used_at_unix: row.get("last_used_at"),
            })
            .collect())
    }

    /// Lets an identity sign in to an account. The caller has checked who uses
    /// the account and holds the claim of the identity.
    pub async fn link_provider(
        &self,
        account: &ProviderFlowAccount,
        provider: &str,
        person: &ProviderPerson,
        key: &CommunicationEvidenceKey,
    ) -> Result<ProviderLinkOutcome, AuthSessionError> {
        let mut client = self.auth_client().await?;
        let transaction = client.transaction().await?;
        locked_principal(&transaction, account.user_id).await?;
        let live = transaction
            .query_opt(
                "SELECT 1 FROM auth_sessions AS session
                 JOIN users ON users.id = session.user_id
                 WHERE session.session_id = $1 AND session.user_id = $2
                   AND session.revoked_at IS NULL AND session.expires_at > now()
                   AND session.auth_epoch_at_issue = users.auth_epoch
                   AND NOT users.is_banned AND NOT users.privacy_erasure_pending",
                &[&account.session_id, &account.user_id],
            )
            .await?;
        if live.is_none() {
            return Err(AuthSessionError::InvalidToken);
        }
        let owner: Option<i32> = transaction
            .query_opt(
                "SELECT user_id FROM auth_external_identities WHERE issuer = $1 AND subject = $2",
                &[&person.issuer, &person.subject],
            )
            .await?
            .map(|row| row.get("user_id"));
        match owner {
            Some(owner) if owner == account.user_id => return Ok(ProviderLinkOutcome::Already),
            Some(_) => return Ok(ProviderLinkOutcome::OtherAccount),
            None => {}
        }
        let linked = transaction
            .execute(
                "INSERT INTO auth_external_identities (user_id, issuer, subject, provider)
                 VALUES ($1, $2, $3, $4) ON CONFLICT DO NOTHING",
                &[&account.user_id, &person.issuer, &person.subject, &provider],
            )
            .await?;
        if linked == 0 {
            return Ok(ProviderLinkOutcome::ProviderInUse);
        }
        queue_notice(
            &transaction,
            account.universe_id,
            account.user_id,
            "sign_in_linked",
            key,
        )
        .await?;
        transaction.commit().await?;
        Ok(ProviderLinkOutcome::Linked)
    }

    /// Takes a way to sign in away, with the staff roles that came with it, and
    /// ends the other sessions. `usable` are the providers offered now.
    pub async fn unlink_provider(
        &self,
        account: &ProviderFlowAccount,
        provider: &str,
        usable: &[String],
        key: &CommunicationEvidenceKey,
    ) -> Result<ProviderUnlinkOutcome, AuthSessionError> {
        let mut client = self.auth_client().await?;
        let transaction = client.transaction().await?;
        locked_principal(&transaction, account.user_id).await?;
        let password_hash: String = transaction
            .query_one(
                "SELECT password_hash FROM users WHERE id = $1",
                &[&account.user_id],
            )
            .await?
            .get("password_hash");
        let others: i64 = transaction
            .query_one(
                "SELECT COUNT(*) FROM auth_external_identities
                 WHERE user_id = $1 AND provider <> $2 AND provider = ANY ($3)",
                &[&account.user_id, &provider, &usable],
            )
            .await?
            .get(0);
        let removed = transaction
            .execute(
                "DELETE FROM auth_external_identities WHERE user_id = $1 AND provider = $2",
                &[&account.user_id, &provider],
            )
            .await?;
        if removed == 0 {
            return Ok(ProviderUnlinkOutcome::NotLinked);
        }
        if others == 0 && !password_is_usable(&password_hash) {
            // Dropping the transaction undoes the removal.
            return Ok(ProviderUnlinkOutcome::LastWay);
        }
        remove_provider_roles(&transaction, account.user_id, provider)
            .await
            .map_err(|error| AuthSessionError::Database(error.to_string()))?;
        for statement in [
            "UPDATE auth_refresh_tokens AS token SET revoked_at = now()
             FROM auth_sessions AS session
             WHERE session.user_id = $1 AND session.session_id <> $2
               AND token.session_id = session.session_id AND token.revoked_at IS NULL",
            "UPDATE auth_sessions SET revoked_at = now(), revoke_reason = 'provider_unlinked'
             WHERE user_id = $1 AND session_id <> $2 AND revoked_at IS NULL",
        ] {
            transaction
                .execute(statement, &[&account.user_id, &account.session_id])
                .await?;
        }
        queue_notice(
            &transaction,
            account.universe_id,
            account.user_id,
            "sign_in_unlinked",
            key,
        )
        .await?;
        transaction.commit().await?;
        Ok(ProviderUnlinkOutcome::Unlinked)
    }
}

/// Part of creating an account through a provider.
pub(crate) async fn insert_provider_identity(
    transaction: &Transaction<'_>,
    user_id: i32,
    provider: &str,
    person: &ProviderPerson,
) -> Result<(), tokio_postgres::Error> {
    transaction
        .execute(
            "INSERT INTO auth_external_identities (user_id, issuer, subject, provider, last_used_at)
             VALUES ($1, $2, $3, $4, now())",
            &[&user_id, &person.issuer, &person.subject, &provider],
        )
        .await?;
    Ok(())
}

fn map_flow(row: &tokio_postgres::Row) -> ProviderFlow {
    let account = row
        .get::<_, Option<i32>>("account_number")
        .map(|user_id| ProviderFlowAccount {
            universe_id: row.get("home_universe"),
            user_id,
            session_id: row.get("session_id"),
        });
    ProviderFlow {
        provider: row.get("provider"),
        intent: match (row.get("intent"), account) {
            ("link", Some(account)) => ProviderFlowIntent::Link(account),
            ("confirm", Some(account)) => ProviderFlowIntent::Confirm(account),
            _ => ProviderFlowIntent::SignIn,
        },
        return_path: row.get("return_path"),
        person: row
            .get::<_, Option<String>>("issuer")
            .map(|issuer| ProviderPerson {
                issuer,
                subject: row.get("subject"),
                email: row.get("email"),
                email_verified: row.get("email_verified"),
                suggested_name: row.get("suggested_name"),
                groups: row.get("provider_groups"),
            }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_real_hashes_are_passwords() {
        assert!(password_is_usable(
            "$argon2id$v=19$m=19456,t=2,p=1$salt$hash"
        ));
        for unusable in [NO_PASSWORD, "!privacy-erased!", ""] {
            assert!(!password_is_usable(unusable));
        }
    }
}
