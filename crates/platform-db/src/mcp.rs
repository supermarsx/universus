//! Access tokens of MCP clients, and the record of what they called.
//!
//! A token names its server and universe, `uvp_7_...` or `uvs_7_...`, because
//! account and token numbers repeat between shards: the universe says where to
//! look, and the row found there must be of that universe.

use platform_auth::{AcceptedTerms, AccountConditions, LiveSession};
use serde_json::{json, Value};
use tokio_postgres::GenericClient;

use crate::rbac::write_mcp_token_entry;
use crate::{older_than, Database, StaffAccess, StaffActor, StaffError, StaffScope};

const USABLE_MCP_TOKENS: &str = "mcp_tokens AS token
    JOIN users ON users.id = token.user_id AND users.universe_id = token.universe_id
    LEFT JOIN auth_second_factors AS factor
           ON factor.user_id = users.id AND factor.confirmed_at IS NOT NULL
    LEFT JOIN staff_factor_approvals AS approval ON approval.user_id = users.id
    LEFT JOIN mcp_connections AS connection ON connection.token_id = token.id";

/// What must hold at every call. auth_epoch covers a ban, a new password and
/// the end of all sessions. Any change of the second factor ends the token too,
/// and so does a shorter allowed life. A staff token also needs the permission
/// `mcp:use` in at least one universe, as the page that makes it does.
///
/// A connection (see `mcp_oauth.rs`) counts from the moment its client has
/// fetched the first access token.
const MCP_TOKEN_IS_USABLE: &str = "(token.revoked_at IS NULL
    AND (connection.token_id IS NULL OR connection.code_used_at IS NOT NULL)
    AND token.expires_at > now()
    AND token.auth_epoch_at_issue = users.auth_epoch
    AND NOT users.is_banned
    AND NOT users.privacy_erasure_pending
    AND users.privacy_erased_at IS NULL
    AND factor.confirmed_at IS NOT DISTINCT FROM token.factor_confirmed_at
    AND COALESCE(token.created_at > now() - make_interval(days => (
        SELECT current_value::INTEGER FROM config_parameters
        WHERE current_value ~ '^[0-9]{1,4}$' AND parameter_key = CASE token.server
            WHEN 'staff' THEN 'mcp.staff_token_days_max' ELSE 'mcp.token_days_max' END
        )), FALSE)
    AND (token.server = 'player' OR (
        approval.factor_confirmed_at = factor.confirmed_at
        AND NOT users.privacy_restriction_active
        AND EXISTS (SELECT 1 FROM staff_role_grants AS held
                    JOIN role_permissions USING (role_id)
                    JOIN permissions ON permissions.id = role_permissions.permission_id
                    WHERE held.user_id = users.id
                      AND permissions.name IN ('*', 'mcp:use')
                      AND (held.expires_at IS NULL OR held.expires_at > now())))))";

pub(crate) struct UsableStaffToken {
    pub universe_id: i64,
    /// Whether staff may work from the address of the caller.
    pub address_allowed: bool,
}

pub(crate) async fn usable_staff_token(
    client: &impl GenericClient,
    token_id: i64,
    user_id: i32,
    address: Option<&str>,
) -> Result<Option<UsableStaffToken>, StaffError> {
    Ok(client
        .query_opt(
            &format!(
                "SELECT token.universe_id,
                        cardinality(settings.allowed_networks) = 0
                            OR COALESCE(
                                $3::TEXT::INET <<= ANY (settings.allowed_networks::INET[]),
                                FALSE) AS address_allowed
                 FROM {USABLE_MCP_TOKENS}
                 CROSS JOIN staff_security_settings AS settings
                 WHERE token.id = $1 AND token.user_id = $2 AND token.server = 'staff'
                   AND {MCP_TOKEN_IS_USABLE}"
            ),
            &[&token_id, &user_id, &address],
        )
        .await?
        .map(|row| UsableStaffToken {
            universe_id: row.get("universe_id"),
            address_allowed: row.get("address_allowed"),
        }))
}

/// Whether the account behind a connection is as it was at the consent.
pub(crate) async fn connection_is_usable(
    client: &impl GenericClient,
    token_id: i64,
) -> Result<bool, StaffError> {
    Ok(client
        .query_opt(
            &format!(
                "SELECT 1 FROM {USABLE_MCP_TOKENS}
                 WHERE token.id = $1 AND token.server = 'player' AND {MCP_TOKEN_IS_USABLE}"
            ),
            &[&token_id],
        )
        .await?
        .is_some())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum McpServerKind {
    Player,
    Staff,
}

impl McpServerKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Player => "player",
            Self::Staff => "staff",
        }
    }

    pub(crate) fn prefix(self) -> &'static str {
        match self {
            Self::Player => "uvp",
            Self::Staff => "uvs",
        }
    }
}

/// The universe a token says it is for, if it has the form of one of this
/// server. Whether it is real is a question for that universe's shard.
pub fn mcp_token_universe(server: McpServerKind, secret: &str) -> Option<i64> {
    universe_in(server.prefix(), secret)
}

pub(crate) fn universe_in(prefix: &str, secret: &str) -> Option<i64> {
    let mut parts = secret.splitn(3, '_');
    if parts.next() != Some(prefix) {
        return None;
    }
    let universe = parts.next()?.parse().ok().filter(|id: &i64| *id > 0)?;
    parts
        .next()
        .is_some_and(|random| random.len() >= 40)
        .then_some(universe)
}

#[derive(Debug, Clone)]
pub struct McpTokenRequest {
    pub name: String,
    pub scopes: Vec<String>,
    pub days: i32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpTokenRow {
    pub id: i64,
    pub server: String,
    pub name: String,
    pub scopes: Vec<String>,
    pub created_at_unix: i64,
    pub expires_at_unix: i64,
    pub last_used_at_unix: Option<i64>,
    pub last_client: Option<String>,
    pub revoked_at_unix: Option<i64>,
    /// The client that asked for it. `None` for a token made by hand.
    pub client_id: Option<String>,
    /// Whether it would be accepted now.
    pub usable: bool,
}

/// `secret` is shown to its owner now and never again.
#[derive(Clone)]
pub struct IssuedMcpToken {
    pub secret: String,
    pub token: McpTokenRow,
}

/// The person behind a token that was just checked.
#[derive(Debug, Clone)]
pub struct McpCaller {
    pub token_id: i64,
    pub universe_id: i64,
    pub user_id: i32,
    pub username: String,
    pub email: String,
    pub auth_epoch: i64,
    pub scopes: Vec<String>,
    pub expires_at_unix: i64,
    /// The MCP address that a client asked access for. `None` for a token made
    /// by hand.
    pub resource: Option<String>,
    /// As a session of a player, whatever roles the account has.
    pub session: LiveSession,
}

#[derive(Debug, Clone)]
pub struct McpCallStart {
    pub server: McpServerKind,
    pub universe_id: i64,
    pub user_id: i32,
    pub token_id: i64,
    pub client: Option<String>,
    pub tool: String,
    /// Without free text.
    pub arguments: Value,
    pub decision: &'static str,
    pub reason: String,
    pub rule_id: Option<String>,
    pub policy_version: Option<i64>,
}

#[derive(Debug, Clone, Default)]
pub struct McpCallFilter {
    pub server: Option<String>,
    pub user_id: Option<i32>,
    pub token_id: Option<i64>,
    pub tool: Option<String>,
    pub decision: Option<String>,
    pub from_unix: Option<i64>,
    pub until_unix: Option<i64>,
    pub before_id: Option<i64>,
    pub limit: i64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct McpCallRow {
    pub id: i64,
    pub occurred_at_unix: i64,
    pub server: String,
    pub universe_id: i64,
    pub user_id: i32,
    pub username: Option<String>,
    pub token_id: Option<i64>,
    pub client: Option<String>,
    pub tool: String,
    pub arguments: Value,
    pub decision: String,
    pub reason: String,
    pub rule_id: Option<String>,
    pub policy_version: Option<i64>,
    pub result: Option<String>,
    pub http_status: Option<i32>,
    pub duration_ms: Option<i32>,
    /// The request for approval that the call made.
    pub approval_id: Option<i64>,
}

const TOKEN_COLUMNS: &str = "token.id, token.server, token.name, token.scopes,
    EXTRACT(EPOCH FROM token.created_at)::BIGINT AS created_at,
    EXTRACT(EPOCH FROM token.expires_at)::BIGINT AS expires_at,
    EXTRACT(EPOCH FROM token.last_used_at)::BIGINT AS last_used_at,
    token.last_client,
    EXTRACT(EPOCH FROM token.revoked_at)::BIGINT AS revoked_at,
    (SELECT client_id FROM mcp_connections WHERE token_id = token.id) AS client_id";

fn token_row(row: &tokio_postgres::Row, usable: bool) -> McpTokenRow {
    McpTokenRow {
        id: row.get("id"),
        server: row.get("server"),
        name: row.get("name"),
        scopes: row.get("scopes"),
        created_at_unix: row.get("created_at"),
        expires_at_unix: row.get("expires_at"),
        last_used_at_unix: row.get("last_used_at"),
        last_client: row.get("last_client"),
        revoked_at_unix: row.get("revoked_at"),
        client_id: row.get("client_id"),
        usable,
    }
}

impl Database {
    /// Makes a token for the player server. The caller has checked the session
    /// and a recent proof; `auth_epoch` is that of the session, so that a
    /// password change in between wins.
    pub async fn issue_player_mcp_token(
        &self,
        user_id: i32,
        universe_id: i64,
        auth_epoch: i64,
        request: &McpTokenRequest,
    ) -> Result<IssuedMcpToken, StaffError> {
        let mut client = self.pool.get().await?;
        let transaction = client.transaction().await?;
        let issued = issue(
            &transaction,
            McpServerKind::Player,
            user_id,
            universe_id,
            Some(auth_epoch),
            request,
        )
        .await?;
        transaction.commit().await?;
        Ok(issued)
    }

    /// Makes a token for the staff server, for the staff member themselves. It
    /// is on record in the audit log.
    pub async fn issue_staff_mcp_token(
        &self,
        actor: &StaffActor,
        access: &StaffAccess,
        request: &McpTokenRequest,
    ) -> Result<IssuedMcpToken, StaffError> {
        if actor.session_id().is_none() {
            return Err(StaffError::SessionRequired);
        }
        if !access.recently_proved {
            return Err(StaffError::StepUpRequired);
        }
        let mut client = self.pool.get().await?;
        let transaction = client.transaction().await?;
        let open: bool = transaction
            .query_one(
                "SELECT staff_session_is_open($1) AND EXISTS (
                    SELECT 1 FROM auth_sessions AS session
                    JOIN users ON users.id = session.user_id
                    WHERE session.session_id = $1 AND session.user_id = $2
                      AND session.revoked_at IS NULL AND session.expires_at > now()
                      AND session.auth_epoch_at_issue = users.auth_epoch)",
                &[&actor.session_id(), &access.user_id],
            )
            .await?
            .get(0);
        if !open {
            return Err(StaffError::SessionRequired);
        }
        let issued = issue(
            &transaction,
            McpServerKind::Staff,
            access.user_id,
            access.universe_id,
            None,
            request,
        )
        .await?;
        write_mcp_token_entry(
            &*transaction,
            actor,
            &access.roles,
            "mcp.credential_issued",
            issued.token.id,
            Some(json!({
                "name": issued.token.name,
                "scopes": issued.token.scopes,
                "expiresAtUnix": issued.token.expires_at_unix,
            })),
        )
        .await?;
        transaction.commit().await?;
        Ok(issued)
    }

    /// The newest 100 tokens of one person on one server.
    pub async fn mcp_tokens_of(
        &self,
        server: Option<McpServerKind>,
        universe_id: i64,
        user_id: i32,
    ) -> Result<Vec<McpTokenRow>, StaffError> {
        let rows = self
            .pool
            .get()
            .await?
            .query(
                &format!(
                    "SELECT {TOKEN_COLUMNS}, {MCP_TOKEN_IS_USABLE} AS usable
                     FROM {USABLE_MCP_TOKENS}
                     WHERE token.user_id = $1 AND token.universe_id = $2
                       AND ($3::TEXT IS NULL OR token.server = $3)
                       AND (connection.token_id IS NULL OR connection.code_used_at IS NOT NULL)
                     ORDER BY token.created_at DESC, token.id DESC LIMIT 100"
                ),
                &[&user_id, &universe_id, &server.map(McpServerKind::as_str)],
            )
            .await?;
        Ok(rows
            .iter()
            .map(|row| token_row(row, row.get("usable")))
            .collect())
    }

    /// Ends one of the person's own tokens. Its next call is refused. Ending it
    /// again changes nothing.
    pub async fn revoke_player_mcp_token(
        &self,
        universe_id: i64,
        user_id: i32,
        token_id: i64,
    ) -> Result<(), StaffError> {
        let client = self.pool.get().await?;
        revoke(
            &**client,
            McpServerKind::Player,
            universe_id,
            user_id,
            token_id,
        )
        .await
    }

    pub async fn revoke_staff_mcp_token(
        &self,
        actor: &StaffActor,
        access: &StaffAccess,
        token_id: i64,
    ) -> Result<(), StaffError> {
        if actor.session_id().is_none() {
            return Err(StaffError::SessionRequired);
        }
        let mut client = self.pool.get().await?;
        let transaction = client.transaction().await?;
        revoke(
            &*transaction,
            McpServerKind::Staff,
            access.universe_id,
            access.user_id,
            token_id,
        )
        .await?;
        write_mcp_token_entry(
            &*transaction,
            actor,
            &access.roles,
            "mcp.credential_revoked",
            token_id,
            None,
        )
        .await?;
        Ok(transaction.commit().await?)
    }

    /// Who a token stands for, checked anew for every request. `None` for every
    /// kind of refusal, so that a caller learns nothing about a token.
    pub async fn live_mcp_token(
        &self,
        server: McpServerKind,
        secret: &str,
    ) -> Result<Option<McpCaller>, StaffError> {
        let Some(universe_id) = mcp_token_universe(server, secret) else {
            return Ok(None);
        };
        let digest = platform_auth::refresh_token_digest(secret);
        let client = self.pool.get().await?;
        let Some(row) = client
            .query_opt(
                &format!(
                    "SELECT token.id, token.scopes, token.user_id, users.username::TEXT AS username,
                            users.email::TEXT AS email, users.auth_epoch,
                            EXTRACT(EPOCH FROM token.expires_at)::BIGINT AS expires_at,
                            users.privacy_restriction_active AS restricted,
                            NOT users.email_verified AND users.verification_due_at <= now()
                                AS verification_overdue,
                            CASE WHEN NOT users.email_verified
                                 THEN unix_seconds(users.verification_due_at) END
                                AS verification_due_at_unix,
                            accepted.terms_version, accepted.minimum_age,
                            factor.confirmed_at IS NOT NULL AS second_factor_enrolled,
                            connection.resource,
                            token.last_used_at IS NULL
                                OR token.last_used_at < now() - interval '15 seconds'
                                AS touch
                     FROM {USABLE_MCP_TOKENS}
                     LEFT JOIN LATERAL (
                        SELECT terms_version, minimum_age FROM account_terms_acceptances
                        WHERE user_id = users.id ORDER BY accepted_at DESC LIMIT 1
                     ) AS accepted ON TRUE
                     WHERE token.secret_digest = $1 AND token.server = $2
                       AND token.universe_id = $3 AND {MCP_TOKEN_IS_USABLE}
                       AND (connection.token_id IS NULL OR connection.access_expires_at > now())"
                ),
                &[&&digest[..], &server.as_str(), &universe_id],
            )
            .await?
        else {
            return Ok(None);
        };
        let token_id: i64 = row.get("id");
        if row.get("touch") {
            client
                .execute(
                    "UPDATE mcp_tokens SET last_used_at = now() WHERE id = $1",
                    &[&token_id],
                )
                .await?;
        }
        Ok(Some(McpCaller {
            token_id,
            universe_id,
            user_id: row.get("user_id"),
            username: row.get("username"),
            email: row.get("email"),
            auth_epoch: row.get("auth_epoch"),
            scopes: row.get("scopes"),
            expires_at_unix: row.get("expires_at"),
            resource: row.get("resource"),
            session: LiveSession {
                role: "player".to_string(),
                restricted: row.get("restricted"),
                proof_age_seconds: None,
                second_factor_verified: false,
                second_factor_enrolled: row.get("second_factor_enrolled"),
                conditions: AccountConditions {
                    verification_overdue: row.get("verification_overdue"),
                    verification_due_at_unix: row.get("verification_due_at_unix"),
                    accepted_terms: row
                        .get::<_, Option<String>>("terms_version")
                        .map(|version| AcceptedTerms {
                            version,
                            minimum_age: row.get("minimum_age"),
                        }),
                },
                seasonal: false,
                staff_site: false,
            },
        }))
    }

    /// Puts a call on record before it runs.
    pub async fn begin_mcp_call(&self, call: &McpCallStart) -> Result<i64, StaffError> {
        Ok(self
            .pool
            .get()
            .await?
            .query_one(
                "WITH named AS (
                    UPDATE mcp_tokens SET last_client = $5
                    WHERE id = $4 AND $5::TEXT IS NOT NULL AND last_client IS DISTINCT FROM $5
                 )
                 INSERT INTO mcp_calls (server, universe_id, user_id, token_id, client, tool,
                    arguments, decision, reason, rule_id, policy_version, result)
                 VALUES ($1, $2, $3, $4, $5, left($6, 100), $7, $8, $9, $10, $11,
                         CASE WHEN $8 = 'deny' THEN 'refused' END)
                 RETURNING id",
                &[
                    &call.server.as_str(),
                    &call.universe_id,
                    &call.user_id,
                    &call.token_id,
                    &call.client,
                    &call.tool,
                    &call.arguments,
                    &call.decision,
                    &call.reason,
                    &call.rule_id,
                    &call.policy_version,
                ],
            )
            .await?
            .get("id"))
    }

    pub async fn finish_mcp_call(
        &self,
        call_id: i64,
        http_status: u16,
        duration_ms: i32,
    ) -> Result<(), StaffError> {
        let result = match http_status {
            200..=299 => "done",
            400..=499 => "refused",
            _ => "failed",
        };
        self.pool
            .get()
            .await?
            .execute(
                "UPDATE mcp_calls SET result = $2, http_status = $3, duration_ms = $4
                 WHERE id = $1",
                &[&call_id, &result, &i32::from(http_status), &duration_ms],
            )
            .await?;
        Ok(())
    }

    /// The call asked for approval and did nothing else.
    pub async fn mcp_call_waits(
        &self,
        call_id: i64,
        approval_id: i64,
        duration_ms: i32,
    ) -> Result<(), StaffError> {
        self.pool
            .get()
            .await?
            .execute(
                "UPDATE mcp_calls SET result = 'waiting', approval_id = $2, duration_ms = $3
                 WHERE id = $1",
                &[&call_id, &approval_id, &duration_ms],
            )
            .await?;
        Ok(())
    }

    /// Newest first. A scope limited to universes hides everything else.
    pub async fn search_mcp_calls(
        &self,
        scope: &StaffScope,
        filter: &McpCallFilter,
    ) -> Result<Vec<McpCallRow>, StaffError> {
        if !(1..=200).contains(&filter.limit) {
            return Err(StaffError::Invalid("limit"));
        }
        let universes = match scope {
            StaffScope::Everywhere => None,
            StaffScope::Universes(ids) => Some(ids.clone()),
        };
        let rows = self
            .pool
            .get()
            .await?
            .query(
                &format!(
                    "SELECT call.id, EXTRACT(EPOCH FROM call.occurred_at)::BIGINT AS occurred_at,
                        call.server, call.universe_id, call.user_id,
                        users.username::TEXT AS username, call.token_id, call.client, call.tool,
                        call.arguments, call.decision, call.reason, call.rule_id,
                        call.policy_version, call.result, call.http_status, call.duration_ms,
                        call.approval_id
                 FROM mcp_calls AS call LEFT JOIN users ON users.id = call.user_id
                 WHERE ($1::BIGINT[] IS NULL OR call.universe_id = ANY ($1))
                   AND ($2::TEXT IS NULL OR call.server = $2)
                   AND ($3::INTEGER IS NULL OR call.user_id = $3)
                   AND ($4::BIGINT IS NULL OR call.token_id = $4)
                   AND ($5::TEXT IS NULL OR call.tool = $5)
                   AND ($6::TEXT IS NULL OR call.decision = $6)
                   AND ($7::BIGINT IS NULL OR call.occurred_at >= to_timestamp($7::BIGINT))
                   AND ($8::BIGINT IS NULL OR call.occurred_at < to_timestamp($8::BIGINT))
                   AND {}
                 ORDER BY call.occurred_at DESC, call.id DESC LIMIT $10",
                    older_than("mcp_calls", "call.", "occurred_at", "$9::BIGINT")
                ),
                &[
                    &universes,
                    &filter.server,
                    &filter.user_id,
                    &filter.token_id,
                    &filter.tool,
                    &filter.decision,
                    &filter.from_unix,
                    &filter.until_unix,
                    &filter.before_id,
                    &filter.limit,
                ],
            )
            .await?;
        Ok(rows
            .iter()
            .map(|row| McpCallRow {
                id: row.get("id"),
                occurred_at_unix: row.get("occurred_at"),
                server: row.get("server"),
                universe_id: row.get("universe_id"),
                user_id: row.get("user_id"),
                username: row.get("username"),
                token_id: row.get("token_id"),
                client: row.get("client"),
                tool: row.get("tool"),
                arguments: row.get("arguments"),
                decision: row.get("decision"),
                reason: row.get("reason"),
                rule_id: row.get("rule_id"),
                policy_version: row.get("policy_version"),
                result: row.get("result"),
                http_status: row.get("http_status"),
                duration_ms: row.get("duration_ms"),
                approval_id: row.get("approval_id"),
            })
            .collect())
    }
}

pub(crate) async fn issue(
    transaction: &tokio_postgres::Transaction<'_>,
    server: McpServerKind,
    user_id: i32,
    universe_id: i64,
    auth_epoch: Option<i64>,
    request: &McpTokenRequest,
) -> Result<IssuedMcpToken, StaffError> {
    let name = request.name.trim();
    if !(1..=60).contains(&name.chars().count()) || name.chars().any(char::is_control) {
        return Err(StaffError::Invalid("name"));
    }
    if request.scopes.is_empty() {
        return Err(StaffError::Invalid("scopes"));
    }
    // One at a time for each account, so that the number of tokens holds.
    let account = transaction
        .query_opt(
            "SELECT users.auth_epoch, factor.confirmed_at IS NOT NULL
                        AND COALESCE(approval.factor_confirmed_at = factor.confirmed_at, FALSE)
                        AS approved
             FROM users
             LEFT JOIN auth_second_factors AS factor
                    ON factor.user_id = users.id AND factor.confirmed_at IS NOT NULL
             LEFT JOIN staff_factor_approvals AS approval ON approval.user_id = users.id
             WHERE users.id = $1 AND users.universe_id = $2 AND NOT users.is_banned
             FOR UPDATE OF users",
            &[&user_id, &universe_id],
        )
        .await?
        .filter(|row| auth_epoch.is_none_or(|epoch| epoch == row.get::<_, i64>("auth_epoch")))
        .ok_or(StaffError::SessionRequired)?;
    if server == McpServerKind::Staff && !account.get::<_, bool>("approved") {
        return Err(StaffError::StepUpRequired);
    }
    let limits = transaction
        .query_one(
            "SELECT
                (SELECT current_value::INTEGER FROM config_parameters
                 WHERE parameter_key = $1 AND current_value ~ '^[0-9]{1,4}$') AS days,
                (SELECT current_value::BIGINT FROM config_parameters
                 WHERE parameter_key = 'mcp.tokens_per_person'
                   AND current_value ~ '^[0-9]{1,4}$') AS tokens",
            &[&match server {
                McpServerKind::Player => "mcp.token_days_max",
                McpServerKind::Staff => "mcp.staff_token_days_max",
            }],
        )
        .await?;
    let (Some(days), Some(tokens)) = (
        limits.get::<_, Option<i32>>("days"),
        limits.get::<_, Option<i64>>("tokens"),
    ) else {
        return Err(StaffError::Database(
            "the settings for MCP tokens are missing or malformed".to_string(),
        ));
    };
    if !(1..=days).contains(&request.days) {
        return Err(StaffError::Invalid("days"));
    }
    let held: i64 = transaction
        .query_one(
            &format!(
                "SELECT COUNT(*) FROM {USABLE_MCP_TOKENS}
                 WHERE token.user_id = $1 AND token.server = $2 AND {MCP_TOKEN_IS_USABLE}"
            ),
            &[&user_id, &server.as_str()],
        )
        .await?
        .get(0);
    if held >= tokens {
        return Err(StaffError::Conflict("too_many_tokens"));
    }
    let secret = format!(
        "{}_{universe_id}_{}",
        server.prefix(),
        platform_auth::generate_opaque_refresh_token()
    );
    let digest = platform_auth::refresh_token_digest(&secret);
    let mut scopes = request.scopes.clone();
    scopes.sort();
    scopes.dedup();
    let row = transaction
        .query_one(
            &format!(
                "INSERT INTO mcp_tokens AS token (universe_id, user_id, server, name, secret_digest,
                    scopes, auth_epoch_at_issue, factor_confirmed_at, expires_at)
                 VALUES ($1, $2, $3, $4, $5, $6,
                    (SELECT auth_epoch FROM users WHERE id = $2),
                    (SELECT confirmed_at FROM auth_second_factors WHERE user_id = $2),
                    now() + make_interval(days => $7))
                 RETURNING {TOKEN_COLUMNS}"
            ),
            &[
                &universe_id,
                &user_id,
                &server.as_str(),
                &name,
                &&digest[..],
                &scopes,
                &request.days,
            ],
        )
        .await?;
    Ok(IssuedMcpToken {
        secret,
        token: token_row(&row, true),
    })
}

async fn revoke(
    client: &impl tokio_postgres::GenericClient,
    server: McpServerKind,
    universe_id: i64,
    user_id: i32,
    token_id: i64,
) -> Result<(), StaffError> {
    let found = client
        .execute(
            "UPDATE mcp_tokens SET revoked_at = COALESCE(revoked_at, now())
             WHERE id = $1 AND server = $2 AND universe_id = $3 AND user_id = $4",
            &[&token_id, &server.as_str(), &universe_id, &user_id],
        )
        .await?;
    if found == 1 {
        Ok(())
    } else {
        Err(StaffError::NotFound)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_token_names_its_server_and_universe() {
        let random = platform_auth::generate_opaque_refresh_token();
        let player = format!("uvp_7_{random}");
        assert_eq!(mcp_token_universe(McpServerKind::Player, &player), Some(7));
        assert_eq!(mcp_token_universe(McpServerKind::Staff, &player), None);
        for wrong in [
            String::new(),
            random.clone(),
            format!("uvp_0_{random}"),
            format!("uvp_-1_{random}"),
            format!("uvp__{random}"),
            "uvp_7_short".to_string(),
        ] {
            assert_eq!(mcp_token_universe(McpServerKind::Player, &wrong), None);
        }
    }
}
