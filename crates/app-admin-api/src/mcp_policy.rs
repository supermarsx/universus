//! The policy of the MCP servers, its test tool, the record of calls, and the
//! tokens of staff (MCP-013 to MCP-017, MCP-020, MCP-022).

use std::collections::{BTreeMap, BTreeSet};
use std::time::{SystemTime, UNIX_EPOCH};

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post};
use axum::{Extension, Json, Router};
use platform_auth::Permission;
use platform_db::{
    McpCallFilter, McpPolicyChange, McpPolicyVersion, McpServerKind, McpTokenRequest, McpTokenRow,
    StaffError,
};
use platform_mcp::{
    all_tools, find_tool, scope_writes, scopes, test_call, tools_of, Caller, Tool, Verdict,
};
use platform_policy::{Measure, Policy, Problem, Server};
use serde::Deserialize;
use serde_json::{json, Map, Value};

use crate::auth::{AdminPolicy, RoutePolicy, Staff};
use crate::response::{error, ok, staff_error};
use crate::state::AppState;

const READ: AdminPolicy = AdminPolicy::requires(Permission::SecurityManage);
const CHANGE: AdminPolicy = AdminPolicy::destructive(Permission::SecurityManage);
/// One's own tokens. Every call with one asks for the permission again.
const OWN: AdminPolicy = AdminPolicy::requires(Permission::McpUse);

const DEFAULT_DAYS: i32 = 7;

pub const POLICIES: &[RoutePolicy] = &[
    RoutePolicy::new("GET", "/api/admin/mcp/policy", READ),
    RoutePolicy::new("POST", "/api/admin/mcp/policy", CHANGE),
    RoutePolicy::new("POST", "/api/admin/mcp/policy/test", READ),
    RoutePolicy::new("GET", "/api/admin/mcp/policy/versions", READ),
    RoutePolicy::new("GET", "/api/admin/mcp/policy/versions/:version", READ),
    RoutePolicy::new(
        "POST",
        "/api/admin/mcp/policy/versions/:version/restore",
        CHANGE,
    ),
    RoutePolicy::new("POST", "/api/admin/mcp/servers/:server", CHANGE),
    RoutePolicy::new(
        "GET",
        "/api/admin/mcp/calls",
        AdminPolicy::private_read(Permission::AuditRead),
    ),
    RoutePolicy::new("GET", "/api/admin/mcp/tokens", OWN),
    RoutePolicy::new("POST", "/api/admin/mcp/tokens", OWN),
    RoutePolicy::new("DELETE", "/api/admin/mcp/tokens/:id", OWN),
    RoutePolicy::new("GET", "/api/admin/mcp/users/:id/tokens", READ),
    RoutePolicy::new("POST", "/api/admin/mcp/users/:id/tokens/revoke", CHANGE),
];

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/admin/mcp/policy", get(current).post(replace))
        .route("/api/admin/mcp/policy/test", post(test))
        .route("/api/admin/mcp/policy/versions", get(versions))
        .route("/api/admin/mcp/policy/versions/:version", get(version))
        .route(
            "/api/admin/mcp/policy/versions/:version/restore",
            post(restore),
        )
        .route("/api/admin/mcp/servers/:server", post(switch))
        .route("/api/admin/mcp/calls", get(calls))
        .route("/api/admin/mcp/tokens", get(own_tokens).post(issue))
        .route("/api/admin/mcp/tokens/:id", delete(revoke))
        .route("/api/admin/mcp/users/:id/tokens", get(tokens_of))
        .route("/api/admin/mcp/users/:id/tokens/revoke", post(revoke_all))
}

fn answer(result: Result<Value, StaffError>) -> Response {
    match result {
        Ok(data) => ok(data),
        Err(refused) => staff_error(refused),
    }
}

// ----- The policy ----------------------------------------------------------

fn version_json(version: &McpPolicyVersion) -> Value {
    json!({
        "version": version.version,
        "reason": version.reason,
        "createdBy": version.created_by,
        "createdByName": version.created_by_name,
        "createdAtUnix": version.created_at_unix,
        "restoredFrom": version.restored_from,
    })
}

async fn current(State(state): State<AppState>) -> Response {
    let read = async {
        let policy = state.database.mcp_policy().await?;
        let roles = role_names(&state).await?;
        let tools: Vec<_> = all_tools()
            .map(|tool| {
                json!({
                    "server": tool.server,
                    "name": tool.name,
                    "description": tool.description,
                    "writes": tool.writes,
                    "needsApproval": tool.approval,
                    "approvable": tool.approvable(),
                    "measures": tool.measures().map(Measure::argument).collect::<Vec<_>>(),
                    "scope": tool.scope,
                    "permission": tool.permission.map(Permission::as_str),
                    "inputSchema": tool.input_schema(),
                })
            })
            .collect();
        Ok(json!({
            "current": policy.as_ref().map(version_json),
            "document": policy.as_ref().map(|policy| &policy.document),
            // Not null if the servers cannot use the document and refuse everything.
            "unreadable": match &policy {
                None => Some("there is no policy".to_string()),
                Some(policy) => Policy::read(&policy.document).err(),
            },
            "tools": tools,
            "roles": roles,
        }))
    };
    answer(read.await)
}

/// Every role a rule can name.
async fn role_names(state: &AppState) -> Result<BTreeSet<String>, StaffError> {
    let mut roles: BTreeSet<_> = state
        .database
        .list_staff_roles()
        .await?
        .into_iter()
        .map(|role| role.name)
        .collect();
    roles.insert("player".to_string());
    Ok(roles)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ReplaceBody {
    base_version: i64,
    document: Value,
    reason: String,
}

/// 400 with every problem of the document, or `None`.
async fn problems(state: &AppState, document: &Value) -> Result<Option<Response>, StaffError> {
    let refuse = |problems: Value| {
        (
            StatusCode::BAD_REQUEST,
            Json(json!({
                "status": "error", "error": "policy_invalid", "problems": problems,
            })),
        )
            .into_response()
    };
    let policy = match Policy::deserialize(document) {
        Ok(policy) => policy,
        Err(cause) => {
            return Ok(Some(refuse(json!([
                {"rule": "", "field": "document", "code": cause.to_string()}
            ]))))
        }
    };
    let tools: Vec<_> = all_tools().map(Tool::known).collect();
    let mut problems: Vec<Problem> = policy.problems();
    problems.extend(policy.unknown_names(&tools, &role_names(state).await?));
    Ok((!problems.is_empty()).then(|| refuse(json!(problems))))
}

async fn replace(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
    Json(body): Json<ReplaceBody>,
) -> Response {
    match problems(&state, &body.document).await {
        Ok(None) => {}
        Ok(Some(refusal)) => return refusal,
        Err(refused) => return staff_error(refused),
    }
    let change = McpPolicyChange::Replace {
        base: body.base_version,
        document: body.document,
    };
    save(&state, &staff, change, &body.reason).await
}

async fn save(state: &AppState, staff: &Staff, change: McpPolicyChange, reason: &str) -> Response {
    answer(
        state
            .database
            .change_mcp_policy(&staff.actor, &change, reason)
            .await
            .map(|saved| json!({"current": version_json(&saved), "document": saved.document})),
    )
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct RestoreBody {
    base_version: i64,
    reason: String,
}

async fn restore(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
    Path(version): Path<i64>,
    Json(body): Json<RestoreBody>,
) -> Response {
    // Tools and roles may have changed since.
    let old = match state.database.mcp_policy_at(version).await {
        Ok(old) => old,
        Err(refused) => return staff_error(refused),
    };
    match problems(&state, &old.document).await {
        Ok(None) => {}
        Ok(Some(refusal)) => return refusal,
        Err(refused) => return staff_error(refused),
    }
    let change = McpPolicyChange::Restore {
        base: body.base_version,
        version,
    };
    save(&state, &staff, change, &body.reason).await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SwitchBody {
    on: bool,
    reason: String,
}

/// The switches of the policy document.
const SWITCHES: [&str; 3] = ["player", "staff", "oauth"];

/// Needs no base version: turning a server off must work at once.
async fn switch(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
    Path(server): Path<String>,
    Json(body): Json<SwitchBody>,
) -> Response {
    let Some(server) = SWITCHES.into_iter().find(|known| *known == server) else {
        return staff_error(StaffError::NotFound);
    };
    let change = McpPolicyChange::Switch {
        server,
        on: body.on,
    };
    save(&state, &staff, change, &body.reason).await
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct VersionsQuery {
    before_version: Option<i64>,
    limit: Option<i64>,
}

async fn versions(State(state): State<AppState>, Query(query): Query<VersionsQuery>) -> Response {
    answer(
        state
            .database
            .mcp_policy_versions(query.before_version, query.limit.unwrap_or(50))
            .await
            .map(|versions| json!({"versions": versions.iter().map(version_json).collect::<Vec<_>>()})),
    )
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct CompareQuery {
    /// The one before, if left out.
    compare_with: Option<i64>,
}

async fn version(
    State(state): State<AppState>,
    Path(version): Path<i64>,
    Query(query): Query<CompareQuery>,
) -> Response {
    let read = async {
        let shown = state.database.mcp_policy_at(version).await?;
        let other = match query.compare_with {
            Some(other) => Some(state.database.mcp_policy_at(other).await?),
            None => state
                .database
                .mcp_policy_versions(Some(version), 1)
                .await?
                .into_iter()
                .next(),
        };
        let nothing = json!({});
        let before = other.as_ref().map_or(&nothing, |other| &other.document);
        Ok(json!({
            "shown": version_json(&shown),
            "document": shown.document,
            "comparedWith": other.as_ref().map(version_json),
            "changes": differences(before, &shown.document),
        }))
    };
    answer(read.await)
}

/// The rules and switches that differ, each before and after. `null` is absent.
fn differences(before: &Value, after: &Value) -> Vec<Value> {
    fn parts(document: &Value) -> BTreeMap<String, &Value> {
        let servers = document["servers"].as_object().into_iter().flatten();
        let rules = document["rules"].as_array().into_iter().flatten();
        servers
            .map(|(name, on)| (format!("server:{name}"), on))
            .chain(rules.map(|rule| {
                let id = rule["id"].as_str().unwrap_or_default();
                (format!("rule:{id}"), rule)
            }))
            .collect()
    }
    let (before, after) = (parts(before), parts(after));
    before
        .keys()
        .chain(after.keys())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .filter(|part| before.get(*part) != after.get(*part))
        .map(|part| json!({"part": part, "before": before.get(part), "after": after.get(part)}))
        .collect()
}

// ----- What would happen ---------------------------------------------------

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct TestBody {
    server: Server,
    tool: String,
    #[serde(default)]
    arguments: Map<String, Value>,
    universe_id: i64,
    user_id: i32,
    /// One of the person's tokens. Without it, one with `scopes`.
    token_id: Option<i64>,
    /// All of them, if left out.
    scopes: Option<Vec<String>>,
    /// As the client names itself.
    client: Option<String>,
    /// Now, if left out.
    at_unix: Option<i64>,
    /// A document that is not saved yet, instead of the one in force.
    document: Option<Value>,
}

async fn test(State(state): State<AppState>, Json(body): Json<TestBody>) -> Response {
    let (policy, version) = match &body.document {
        Some(document) => match problems(&state, document).await {
            Ok(None) => (Policy::read(document), None),
            Ok(Some(refusal)) => return refusal,
            Err(refused) => return staff_error(refused),
        },
        None => match state.database.mcp_policy().await {
            Ok(Some(current)) => (Policy::read(&current.document), Some(current.version)),
            Ok(None) => (Err("there is no policy".to_string()), None),
            Err(refused) => return staff_error(refused),
        },
    };
    let decided = |decision: &str, reason: &str, verdict: Option<&Verdict>| {
        ok(json!({
            "decision": decision,
            "reason": reason,
            "rule": verdict.and_then(|verdict| verdict.rule.as_ref()),
            "problem": verdict.and_then(|verdict| verdict.problem.as_ref()),
            "retryAfterSeconds": verdict.and_then(|verdict| verdict.retry_after),
            "policyVersion": version,
        }))
    };
    let Some(tool) = find_tool(body.server, &body.tool) else {
        return decided("deny", "unknown_tool", None);
    };
    let question = CallerQuestion {
        kind: match body.server {
            Server::Player => McpServerKind::Player,
            Server::Staff => McpServerKind::Staff,
        },
        universe_id: body.universe_id,
        user_id: body.user_id,
        token_id: body.token_id,
        scopes: body.scopes,
        client: body.client,
    };
    let caller = match caller(&state, &question).await {
        Ok(Some(caller)) => caller,
        Ok(None) => return decided("deny", "token_not_usable", None),
        Err(refused) => return staff_error(refused),
    };
    let Ok(policy) = policy else {
        return decided("deny", "policy_unreadable", None);
    };
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs() as i64);
    let verdict = test_call(
        &policy,
        &state.limiter,
        tool,
        &caller,
        &body.arguments,
        body.at_unix.unwrap_or(now),
    )
    .await;
    decided(verdict.decision(), verdict.reason, Some(&verdict))
}

/// Whose call it is.
pub(crate) struct CallerQuestion {
    pub kind: McpServerKind,
    pub universe_id: i64,
    pub user_id: i32,
    pub token_id: Option<i64>,
    pub scopes: Option<Vec<String>>,
    pub client: Option<String>,
}

/// `None` if a call would already fail at the token.
pub(crate) async fn caller(
    state: &AppState,
    body: &CallerQuestion,
) -> Result<Option<Caller>, StaffError> {
    let kind = body.kind;
    let server = match kind {
        McpServerKind::Player => Server::Player,
        McpServerKind::Staff => Server::Staff,
    };
    let held = match body.token_id {
        Some(id) => {
            let tokens = state
                .database
                .mcp_tokens_of(Some(kind), body.universe_id, body.user_id)
                .await?;
            match tokens.into_iter().find(|token| token.id == id) {
                Some(token) if token.usable => token.scopes,
                Some(_) => return Ok(None),
                None => return Err(StaffError::NotFound),
            }
        }
        None => body.scopes.clone().unwrap_or_else(|| {
            scopes(server)
                .iter()
                .map(|(scope, _)| scope.to_string())
                .collect()
        }),
    };
    let (roles, permissions) = match server {
        Server::Player => (vec!["player".to_string()], Vec::new()),
        Server::Staff => match state.database.staff_rights(body.user_id).await? {
            Some(rights) if rights.universe_id == body.universe_id && rights.is_staff() => {
                (rights.roles.clone(), rights.permission_names())
            }
            _ => return Ok(None),
        },
    };
    Ok(Some(Caller {
        universe_id: body.universe_id,
        user_id: i64::from(body.user_id),
        token_id: body.token_id,
        roles,
        scopes: held.into_iter().collect(),
        permissions,
        client: body.client.clone(),
    }))
}

// ----- What happened -------------------------------------------------------

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct CallsQuery {
    server: Option<String>,
    user_id: Option<i32>,
    token_id: Option<i64>,
    tool: Option<String>,
    decision: Option<String>,
    from_unix: Option<i64>,
    until_unix: Option<i64>,
    before_id: Option<i64>,
    limit: Option<i64>,
}

async fn calls(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
    Query(query): Query<CallsQuery>,
) -> Response {
    let Some(scope) = staff.access.scope(Permission::AuditRead) else {
        return error(StatusCode::FORBIDDEN, "permission_denied");
    };
    let filter = McpCallFilter {
        server: query.server,
        user_id: query.user_id,
        token_id: query.token_id,
        tool: query.tool,
        decision: query.decision,
        from_unix: query.from_unix,
        until_unix: query.until_unix,
        before_id: query.before_id,
        limit: query.limit.unwrap_or(50),
    };
    let found = state.database.search_mcp_calls(&scope, &filter).await;
    answer(found.map(|calls| {
        json!({"calls": calls.iter().map(|call| json!({
            "id": call.id,
            "occurredAtUnix": call.occurred_at_unix,
            "server": call.server,
            "universeId": call.universe_id,
            "userId": call.user_id,
            "username": call.username,
            "tokenId": call.token_id,
            "client": call.client,
            "tool": call.tool,
            "arguments": call.arguments,
            "decision": call.decision,
            "reason": call.reason,
            "rule": call.rule_id,
            "policyVersion": call.policy_version,
            "result": call.result,
            "httpStatus": call.http_status,
            "durationMs": call.duration_ms,
            "approvalId": call.approval_id,
        })).collect::<Vec<_>>()})
    }))
}

// ----- Tokens --------------------------------------------------------------

fn token_json(token: &McpTokenRow) -> Value {
    json!({
        "id": token.id,
        "server": token.server,
        "name": token.name,
        "scopes": token.scopes,
        "createdAtUnix": token.created_at_unix,
        "expiresAtUnix": token.expires_at_unix,
        "lastUsedAtUnix": token.last_used_at_unix,
        "lastClient": token.last_client,
        "revokedAtUnix": token.revoked_at_unix,
        "clientId": token.client_id,
        "usable": token.usable,
    })
}

fn tokens_json(tokens: &[McpTokenRow]) -> Value {
    tokens.iter().map(token_json).collect()
}

fn server_url() -> Option<String> {
    std::env::var("MCP_STAFF_PUBLIC_URL")
        .ok()
        .map(|url| url.trim().to_string())
        .filter(|url| !url.is_empty())
}

async fn own_tokens(State(state): State<AppState>, Extension(staff): Extension<Staff>) -> Response {
    let read = async {
        let tokens = state
            .database
            .mcp_tokens_of(
                Some(McpServerKind::Staff),
                staff.access.universe_id,
                staff.access.user_id,
            )
            .await?;
        let settings = state
            .database
            .whole_settings(&["mcp.staff_token_days_max", "mcp.tokens_per_person"])
            .await?;
        // Only what the roles would let a token do.
        let held = staff.access.permission_names();
        let scopes: Vec<_> = scopes(Server::Staff)
            .iter()
            .filter(|(scope, _)| {
                tools_of(Server::Staff).any(|tool| {
                    tool.scope == *scope
                        && tool
                            .permission
                            .is_some_and(|permission| permission.granted_by(&held))
                })
            })
            .map(|(scope, description)| {
                json!({"scope": scope, "description": description, "writes": scope_writes(scope)})
            })
            .collect();
        Ok(json!({
            "tokens": tokens_json(&tokens),
            "scopes": scopes,
            "defaultDays": DEFAULT_DAYS,
            "maxDays": settings.get("mcp.staff_token_days_max"),
            "maxTokens": settings.get("mcp.tokens_per_person"),
            "serverUrl": server_url(),
        }))
    };
    answer(read.await)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct IssueBody {
    name: String,
    scopes: Vec<String>,
    days: Option<i32>,
}

async fn issue(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
    Json(body): Json<IssueBody>,
) -> Response {
    let known = scopes(Server::Staff);
    if !body
        .scopes
        .iter()
        .all(|scope| known.iter().any(|(known, _)| known == scope))
    {
        return staff_error(StaffError::Invalid("scopes"));
    }
    let request = McpTokenRequest {
        name: body.name,
        scopes: body.scopes,
        days: body.days.unwrap_or(DEFAULT_DAYS),
    };
    answer(
        state
            .database
            .issue_staff_mcp_token(&staff.actor, &staff.access, &request)
            .await
            .map(|issued| {
                json!({
                    // Shown this once.
                    "secret": issued.secret,
                    "token": token_json(&issued.token),
                    "serverUrl": server_url(),
                })
            }),
    )
}

async fn revoke(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
    Path(id): Path<i64>,
) -> Response {
    answer(
        state
            .database
            .revoke_staff_mcp_token(&staff.actor, &staff.access, id)
            .await
            .map(|()| json!({"revoked": true})),
    )
}

async fn tokens_of(State(state): State<AppState>, Path(user_id): Path<i32>) -> Response {
    let read = async {
        let universe_id = state.database.player_universe(user_id).await?;
        let tokens = state
            .database
            .mcp_tokens_of(None, universe_id, user_id)
            .await?;
        Ok(json!({"universeId": universe_id, "userId": user_id, "tokens": tokens_json(&tokens)}))
    };
    answer(read.await)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ReasonBody {
    reason: String,
}

async fn revoke_all(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
    Path(user_id): Path<i32>,
    Json(body): Json<ReasonBody>,
) -> Response {
    answer(
        state
            .database
            .revoke_mcp_tokens_of(&staff.actor, user_id, &body.reason)
            .await
            .map(|revoked| json!({"revoked": revoked})),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_changed_is_listed() {
        let before = json!({"servers": {"player": true, "staff": false},
            "rules": [{"id": "a", "effect": "allow"}, {"id": "b", "effect": "deny"}]});
        let after = json!({"servers": {"player": true, "staff": true},
            "rules": [{"id": "b", "effect": "deny"}, {"id": "c", "effect": "deny"}]});
        assert_eq!(
            differences(&before, &after),
            [
                json!({"part": "rule:a", "before": {"id": "a", "effect": "allow"}, "after": null}),
                json!({"part": "rule:c", "before": null, "after": {"id": "c", "effect": "deny"}}),
                json!({"part": "server:staff", "before": false, "after": true}),
            ]
        );
    }
}
