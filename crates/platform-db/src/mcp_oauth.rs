//! Clients that ask a player for access to the MCP server (MCP-001).
//!
//! The player's consent makes a connection: a token as in `mcp.rs`, whose
//! secret the client gets for a code, and gets anew for each refresh token. Of
//! codes, access tokens and refresh tokens only digests are stored. What the
//! texts must look like is checked before, by `platform_mcp::oauth`.

use crate::mcp::{connection_is_usable, issue, universe_in};
use crate::{Database, McpServerKind, McpTokenRequest, StaffError};

/// The code travels through the browser, so it lives only for the way back.
const CODE_SECONDS: i32 = 60;
pub const ACCESS_TOKEN_SECONDS: i32 = 3_600;
/// A client that stays away for longer has to ask again.
const REFRESH_TOKEN_DAYS: i32 = 30;
/// After that the player is asked again, or earlier if `mcp.token_days_max` is
/// less.
const CONNECTION_DAYS: u32 = 90;
const UNUSED_CLIENT_HOURS: i32 = 24;

const CODE: &str = "uvc";
const REFRESH: &str = "uvr";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpClient {
    pub client_id: String,
    pub name: String,
    pub redirect_uris: Vec<String>,
}

/// What a player agreed to.
#[derive(Debug, Clone)]
pub struct McpConsent {
    pub client_id: String,
    pub client_name: String,
    pub redirect_uri: String,
    pub resource: String,
    pub code_challenge: String,
    pub scopes: Vec<String>,
}

/// What a client shows for its first tokens.
#[derive(Debug, Clone)]
pub struct McpCodeProof {
    pub client_id: String,
    /// OAuth 2.1 leaves it out; whoever sends it must send the right one.
    pub redirect_uri: Option<String>,
    pub resource: String,
    /// Made from the verifier.
    pub code_challenge: String,
}

/// Shown to the client now and never again.
#[derive(Clone)]
pub struct McpGrantedTokens {
    pub access_token: String,
    pub refresh_token: String,
    pub scopes: Vec<String>,
}

/// The universe that a code or refresh token says it is for.
pub fn mcp_grant_universe(secret: &str) -> Option<i64> {
    universe_in(CODE, secret).or_else(|| universe_in(REFRESH, secret))
}

fn new_secret(prefix: &str, universe_id: i64) -> (String, [u8; 32]) {
    let random = platform_auth::generate_opaque_refresh_token();
    let secret = format!("{prefix}_{universe_id}_{random}");
    let digest = platform_auth::refresh_token_digest(&secret);
    (secret, digest)
}

impl Database {
    /// Remembers a client that registered itself, and forgets the ones whose
    /// time is over. In the database that all shards share.
    pub async fn register_mcp_client(
        &self,
        name: &str,
        redirect_uris: &[String],
    ) -> Result<McpClient, StaffError> {
        let client = self.pool.get().await?;
        client
            .execute("DELETE FROM mcp_clients WHERE expires_at <= now()", &[])
            .await?;
        let client_id = format!("uvd_{}", platform_auth::generate_opaque_refresh_token());
        client
            .execute(
                "INSERT INTO mcp_clients (client_id, name, redirect_uris, expires_at)
                 VALUES ($1, $2, $3, now() + make_interval(hours => $4))",
                &[&client_id, &name, &redirect_uris, &UNUSED_CLIENT_HOURS],
            )
            .await?;
        Ok(McpClient {
            client_id,
            name: name.to_string(),
            redirect_uris: redirect_uris.to_vec(),
        })
    }

    pub async fn registered_mcp_client(
        &self,
        client_id: &str,
    ) -> Result<Option<McpClient>, StaffError> {
        Ok(self
            .pool
            .get()
            .await?
            .query_opt(
                "SELECT client_id, name, redirect_uris FROM mcp_clients
                 WHERE client_id = $1 AND expires_at > now()",
                &[&client_id],
            )
            .await?
            .map(|row| McpClient {
                client_id: row.get("client_id"),
                name: row.get("name"),
                redirect_uris: row.get("redirect_uris"),
            }))
    }

    /// Keeps a registration for as long as a connection made now can last.
    pub async fn keep_mcp_client(&self, client_id: &str) -> Result<(), StaffError> {
        self.pool
            .get()
            .await?
            .execute(
                "UPDATE mcp_clients SET expires_at = now() + make_interval(days => $2)
                 WHERE client_id = $1",
                &[&client_id, &(CONNECTION_DAYS as i32)],
            )
            .await?;
        Ok(())
    }

    /// Records the consent and returns the code for the client. The caller has
    /// checked the session, a recent proof, the client and what it asks for;
    /// `auth_epoch` is that of the session.
    pub async fn agree_to_mcp_client(
        &self,
        user_id: i32,
        universe_id: i64,
        auth_epoch: i64,
        consent: &McpConsent,
    ) -> Result<String, StaffError> {
        let settings = self.whole_settings(&["mcp.token_days_max"]).await?;
        let days = settings
            .get("mcp.token_days_max")
            .map_or(CONNECTION_DAYS, |most| CONNECTION_DAYS.min(*most));
        let mut client = self.pool.get().await?;
        let transaction = client.transaction().await?;
        // The secret made here is never told to anybody.
        let token = issue(
            &transaction,
            McpServerKind::Player,
            user_id,
            universe_id,
            Some(auth_epoch),
            &McpTokenRequest {
                name: consent.client_name.clone(),
                scopes: consent.scopes.clone(),
                days: i32::try_from(days).unwrap_or(1),
            },
        )
        .await?
        .token;
        // Only the newest consent waits for its client, so waiting ones cannot
        // pile up beside the limit on tokens.
        transaction
            .execute(
                "DELETE FROM mcp_tokens USING mcp_connections AS waiting
                 WHERE waiting.token_id = mcp_tokens.id AND waiting.code_used_at IS NULL
                   AND mcp_tokens.user_id = $1",
                &[&user_id],
            )
            .await?;
        let (code, digest) = new_secret(CODE, universe_id);
        transaction
            .execute(
                "INSERT INTO mcp_connections (token_id, client_id, redirect_uri, resource,
                    code_digest, code_challenge, code_expires_at)
                 VALUES ($1, $2, $3, $4, $5, $6, now() + make_interval(secs => $7))",
                &[
                    &token.id,
                    &consent.client_id,
                    &consent.redirect_uri,
                    &consent.resource,
                    &&digest[..],
                    &consent.code_challenge,
                    &f64::from(CODE_SECONDS),
                ],
            )
            .await?;
        transaction.commit().await?;
        Ok(code)
    }

    /// The first tokens for a code. `None` for every kind of refusal. A code
    /// that comes a second time was stolen by one of the two who sent it, so it
    /// ends the connection (OAuth 2.1, section 4.1.3).
    pub async fn exchange_mcp_code(
        &self,
        code: &str,
        proof: &McpCodeProof,
    ) -> Result<Option<McpGrantedTokens>, StaffError> {
        let Some(universe_id) = universe_in(CODE, code) else {
            return Ok(None);
        };
        let digest = platform_auth::refresh_token_digest(code);
        let mut client = self.pool.get().await?;
        let transaction = client.transaction().await?;
        let Some(row) = transaction
            .query_opt(
                "SELECT connection.token_id, connection.client_id, connection.redirect_uri,
                        connection.resource, connection.code_challenge,
                        connection.code_used_at IS NOT NULL AS used,
                        connection.code_expires_at > now() AS in_time
                 FROM mcp_connections AS connection
                 JOIN mcp_tokens AS token ON token.id = connection.token_id
                 WHERE connection.code_digest = $1 AND token.universe_id = $2
                 FOR UPDATE OF connection",
                &[&&digest[..], &universe_id],
            )
            .await?
        else {
            return Ok(None);
        };
        let token_id: i64 = row.get("token_id");
        if row.get("used") {
            end(&transaction, token_id).await?;
            transaction.commit().await?;
            tracing::warn!(token_id, "a code of an MCP client came twice");
            return Ok(None);
        }
        let is = |column: &str, given: &str| row.get::<_, &str>(column) == given;
        let fits = row.get::<_, bool>("in_time")
            && is("client_id", &proof.client_id)
            && is("resource", &proof.resource)
            && is("code_challenge", &proof.code_challenge)
            && proof
                .redirect_uri
                .as_deref()
                .is_none_or(|given| is("redirect_uri", given));
        if !fits {
            return Ok(None);
        }
        let granted = grant(&transaction, token_id, universe_id).await?;
        // A ban or a new password since the consent undoes all of this.
        if !connection_is_usable(&*transaction, token_id).await? {
            return Ok(None);
        }
        transaction.commit().await?;
        Ok(Some(granted))
    }

    /// New tokens for a refresh token, which works once. One that comes a
    /// second time ends the connection (OAuth 2.1, section 4.3.1).
    pub async fn refresh_mcp_tokens(
        &self,
        refresh_token: &str,
        client_id: &str,
        resource: &str,
    ) -> Result<Option<McpGrantedTokens>, StaffError> {
        let Some(universe_id) = universe_in(REFRESH, refresh_token) else {
            return Ok(None);
        };
        let digest = platform_auth::refresh_token_digest(refresh_token);
        let mut client = self.pool.get().await?;
        let transaction = client.transaction().await?;
        // The connection is locked too: its other refresh tokens wait.
        let Some(row) = transaction
            .query_opt(
                "SELECT connection.token_id, connection.client_id, connection.resource,
                        refresh.used_at IS NOT NULL AS used,
                        refresh.expires_at > now() AS in_time
                 FROM mcp_refresh_tokens AS refresh
                 JOIN mcp_connections AS connection ON connection.token_id = refresh.token_id
                 JOIN mcp_tokens AS token ON token.id = connection.token_id
                 WHERE refresh.secret_digest = $1 AND token.universe_id = $2
                 FOR UPDATE OF refresh, connection",
                &[&&digest[..], &universe_id],
            )
            .await?
        else {
            return Ok(None);
        };
        let token_id: i64 = row.get("token_id");
        if row.get("used") {
            end(&transaction, token_id).await?;
            transaction.commit().await?;
            tracing::warn!(token_id, "a refresh token of an MCP client came twice");
            return Ok(None);
        }
        let fits = row.get::<_, bool>("in_time")
            && row.get::<_, &str>("client_id") == client_id
            && row.get::<_, &str>("resource") == resource;
        if !fits || !connection_is_usable(&*transaction, token_id).await? {
            return Ok(None);
        }
        transaction
            .execute(
                "UPDATE mcp_refresh_tokens SET used_at = now() WHERE secret_digest = $1",
                &[&&digest[..]],
            )
            .await?;
        transaction
            .execute(
                "DELETE FROM mcp_refresh_tokens WHERE token_id = $1 AND expires_at <= now()",
                &[&token_id],
            )
            .await?;
        let granted = grant(&transaction, token_id, universe_id).await?;
        transaction.commit().await?;
        Ok(Some(granted))
    }

    /// Ends a connection for its client, by an access or a refresh token
    /// (RFC 7009). `false` if there is none of this client.
    pub async fn end_mcp_connection(
        &self,
        secret: &str,
        client_id: &str,
    ) -> Result<bool, StaffError> {
        let digest = platform_auth::refresh_token_digest(secret);
        Ok(self
            .pool
            .get()
            .await?
            .execute(
                "UPDATE mcp_tokens SET revoked_at = COALESCE(revoked_at, now())
                 FROM mcp_connections AS connection
                 WHERE connection.token_id = mcp_tokens.id AND connection.client_id = $2
                   AND (mcp_tokens.secret_digest = $1 OR EXISTS (
                        SELECT 1 FROM mcp_refresh_tokens AS refresh
                        WHERE refresh.token_id = mcp_tokens.id AND refresh.secret_digest = $1))",
                &[&&digest[..], &client_id],
            )
            .await?
            > 0)
    }
}

async fn end(
    transaction: &tokio_postgres::Transaction<'_>,
    token_id: i64,
) -> Result<(), StaffError> {
    transaction
        .execute(
            "UPDATE mcp_tokens SET revoked_at = COALESCE(revoked_at, now()) WHERE id = $1",
            &[&token_id],
        )
        .await?;
    Ok(())
}

/// Gives a connection a new pair. The access token before it ends.
async fn grant(
    transaction: &tokio_postgres::Transaction<'_>,
    token_id: i64,
    universe_id: i64,
) -> Result<McpGrantedTokens, StaffError> {
    let (access_token, access_digest) = new_secret(McpServerKind::Player.prefix(), universe_id);
    let (refresh_token, refresh_digest) = new_secret(REFRESH, universe_id);
    let scopes = transaction
        .query_one(
            "UPDATE mcp_tokens SET secret_digest = $2 WHERE id = $1 RETURNING scopes",
            &[&token_id, &&access_digest[..]],
        )
        .await?
        .get("scopes");
    transaction
        .execute(
            "UPDATE mcp_connections SET code_used_at = COALESCE(code_used_at, now()),
                access_expires_at = now() + make_interval(secs => $2)
             WHERE token_id = $1",
            &[&token_id, &f64::from(ACCESS_TOKEN_SECONDS)],
        )
        .await?;
    transaction
        .execute(
            "INSERT INTO mcp_refresh_tokens (secret_digest, token_id, expires_at)
             SELECT $2, id, LEAST(expires_at, now() + make_interval(days => $3))
             FROM mcp_tokens WHERE id = $1",
            &[&token_id, &&refresh_digest[..], &REFRESH_TOKEN_DAYS],
        )
        .await?;
    Ok(McpGrantedTokens {
        access_token,
        refresh_token,
        scopes,
    })
}
