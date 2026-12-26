//! A player's own tokens for the MCP server (MCP-004, MCP-005). The server
//! itself is `app-mcp-gateway`.

use axum::extract::rejection::QueryRejection;
use axum::extract::{Path, Query};
use axum::http::{header, HeaderValue, StatusCode};
use axum::routing::{delete, get, post};
use axum::{Extension, Router};
use platform_auth::LiveSession;
use platform_db::{McpServerKind, McpTokenRequest, McpTokenRow, StaffError};
use platform_policy::Server;
use serde::Deserialize;
use serde_json::{json, Value};

use super::messages::{body, caller, Body, Db, Handled};
use crate::auth_guard::{refusal, require_recent_proof, AuthUser, AuthenticatedClaims};
use crate::authorization::{rule, ActorPolicy, RouteAuthorization};
use crate::response::{bad_request, service_unavailable, success, Rejection};

const DEFAULT_DAYS: i32 = 30;

pub const POLICIES: &[RouteAuthorization] = &[
    rule!("GET", "/api/mcp/tokens", ActorPolicy::Player),
    rule!("POST", "/api/mcp/tokens", ActorPolicy::Player),
    rule!("DELETE", "/api/mcp/tokens/:token_id", ActorPolicy::Player),
    rule!("GET", "/api/mcp/actions", ActorPolicy::Player),
];

pub fn router() -> Router {
    Router::new()
        .route("/api/mcp/tokens", get(list_handler))
        .route("/api/mcp/tokens", post(issue_handler))
        .route("/api/mcp/tokens/:token_id", delete(revoke_handler))
        .route("/api/mcp/actions", get(actions_handler))
}

fn token_json(token: &McpTokenRow) -> Value {
    json!({
        "id": token.id,
        "name": token.name,
        "scopes": token.scopes,
        "createdAtUnix": token.created_at_unix,
        "expiresAtUnix": token.expires_at_unix,
        "lastUsedAtUnix": token.last_used_at_unix,
        "lastClient": token.last_client,
        "revokedAtUnix": token.revoked_at_unix,
        // The app that asked for it, or null for a token made by hand.
        "clientId": token.client_id,
        "usable": token.usable,
    })
}

/// `writes`: the page never ticks it for the player.
pub(super) fn scope_json(scope: &str, description: &str) -> Value {
    json!({
        "scope": scope,
        "description": description,
        "writes": platform_mcp::scope_writes(scope),
    })
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ActionsQuery {
    before_id: Option<i64>,
    limit: Option<i64>,
}

/// What assistants did in the player's name (MCP-022), newest first.
async fn actions_handler(
    AuthUser(user): AuthUser,
    Extension(db): Db,
    query: Result<Query<ActionsQuery>, QueryRejection>,
) -> Handled {
    let (user_id, database) = caller(&user, db)?;
    let Query(query) = query.map_err(|_| Rejection::from(bad_request("Invalid page")))?;
    let actions = database
        .mcp_actions_of(user_id, query.before_id, query.limit.unwrap_or(50))
        .await
        .map_err(refuse)?;
    Ok(success(
        json!({"actions": actions.iter().map(|action| json!({
        "id": action.id,
        "occurredAtUnix": action.created_at_unix,
        "client": action.client,
        "tool": action.tool,
        "arguments": action.arguments,
        // done, running, or unknown: the game did not say.
        "state": action.state,
    })).collect::<Vec<_>>()}),
    ))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct IssueRequest {
    name: String,
    scopes: Vec<String>,
    days: Option<i32>,
}

/// Everything the page needs. The secret of a token is never in here.
async fn list_handler(AuthUser(user): AuthUser, Extension(db): Db) -> Handled {
    let (user_id, database) = caller(&user, db)?;
    let universe_id = universe_of(&user)?;
    let tokens = database
        .mcp_tokens_of(Some(McpServerKind::Player), universe_id, user_id)
        .await
        .map_err(refuse)?;
    let settings = database
        .whole_settings(&["mcp.token_days_max", "mcp.tokens_per_person"])
        .await
        .map_err(refuse)?;
    let scopes: Vec<_> = platform_mcp::scopes(Server::Player)
        .iter()
        .map(|(scope, description)| {
            let mut item = scope_json(scope, description);
            item["tools"] = json!(platform_mcp::tools_of(Server::Player)
                .filter(|tool| tool.scope == *scope)
                .map(|tool| json!({"name": tool.name, "description": tool.description}))
                .collect::<Vec<_>>());
            item
        })
        .collect();
    Ok(success(json!({
        "tokens": tokens.iter().map(token_json).collect::<Vec<_>>(),
        "scopes": scopes,
        "defaultDays": DEFAULT_DAYS,
        "maxDays": settings.get("mcp.token_days_max"),
        "maxTokens": settings.get("mcp.tokens_per_person"),
        "serverUrl": server_url(),
    })))
}

async fn issue_handler(
    AuthenticatedClaims(claims): AuthenticatedClaims,
    AuthUser(user): AuthUser,
    session: Option<Extension<LiveSession>>,
    Extension(db): Db,
    payload: Body<IssueRequest>,
) -> Handled {
    let (user_id, database) = caller(&user, db)?;
    let universe_id = universe_of(&user)?;
    require_recent_proof(session.as_deref())?;
    let input = body(payload)?;
    let known = platform_mcp::scopes(Server::Player);
    if input.scopes.len() > 50
        || !input.scopes.iter().all(|scope| {
            known.iter().any(|(known, _)| known == scope)
                || scope
                    .strip_prefix("tool:")
                    .is_some_and(|name| platform_mcp::find_tool(Server::Player, name).is_some())
        })
    {
        return Err(refuse(StaffError::Invalid("scopes")));
    }
    let request = McpTokenRequest {
        name: input.name,
        scopes: input.scopes,
        days: input.days.unwrap_or(DEFAULT_DAYS),
    };
    let issued = database
        .issue_player_mcp_token(user_id, universe_id, claims.auth_epoch, &request)
        .await
        .map_err(refuse)?;
    let mut response = success(json!({
        // Shown this once.
        "secret": issued.secret,
        "token": token_json(&issued.token),
        "serverUrl": server_url(),
    }));
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    Ok(response)
}

async fn revoke_handler(
    AuthUser(user): AuthUser,
    Path(token_id): Path<i64>,
    Extension(db): Db,
) -> Handled {
    let (user_id, database) = caller(&user, db)?;
    database
        .revoke_player_mcp_token(universe_of(&user)?, user_id, token_id)
        .await
        .map_err(refuse)?;
    Ok(success(json!({"revoked": true})))
}

/// Where players reach the MCP server, if the operator has said so.
fn server_url() -> Option<String> {
    std::env::var("MCP_PUBLIC_URL")
        .ok()
        .map(|url| url.trim().to_string())
        .filter(|url| !url.is_empty())
}

pub(super) fn universe_of(user: &platform_auth::AuthUser) -> Result<i64, Rejection> {
    user.universe_id
        .ok_or_else(|| bad_request("The session belongs to no universe").into())
}

pub(super) fn refuse(error: StaffError) -> Rejection {
    let (code, message) = match &error {
        StaffError::NotFound => ("token_not_found", "There is no such token"),
        StaffError::SessionRequired => ("session_over", "Sign in again"),
        StaffError::Invalid("name") => (
            "token_name_invalid",
            "The name must have 1 to 60 characters",
        ),
        StaffError::Invalid("scopes") => (
            "token_scopes_missing",
            "Choose at least one of the listed scopes",
        ),
        StaffError::Invalid("days") => ("token_days_invalid", "The token cannot live that long"),
        StaffError::Invalid("limit") => ("invalid_request", "A page has 1 to 100 entries"),
        StaffError::Conflict("too_many_tokens") => (
            "too_many_tokens",
            "You have as many tokens as you may have. Revoke one first.",
        ),
        _ => {
            tracing::error!(%error, "MCP token request failed");
            return service_unavailable("MCP tokens are unavailable").into();
        }
    };
    let status = match error {
        StaffError::SessionRequired => StatusCode::UNAUTHORIZED,
        _ => StatusCode::from_u16(error.status()).unwrap_or(StatusCode::BAD_REQUEST),
    };
    refusal(status, code, message).into()
}
