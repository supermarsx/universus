//! Requests of staff assistants that wait for another member of staff
//! (MCP-011).
//!
//! An approved request goes through the route of its tool, in this process, for
//! the person who asked. `platform_db::StaffAction` checks both people in the
//! transaction of the change and marks the request as done there, so that it
//! happens once. A change on another shard goes through [`crate::mcp_changes`].
//!
//! `state` is always that of the shard with the request.

use std::time::{SystemTime, UNIX_EPOCH};

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Extension, Json, Router};
use platform_auth::Permission;
use platform_db::{
    McpApproval, McpApprovalEnd, McpApprovalFilter, McpServerKind, StaffActor, StaffError,
    StaffScope,
};
use platform_mcp::{find_tool, judge_again, Caller, Tool, Wire};
use platform_policy::{Effect, Policy, Server};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::auth::{AdminPolicy, RoutePolicy, Staff};
use crate::mcp_changes::{go_on, send};
use crate::mcp_places::{named_place, place_of_request};
use crate::mcp_policy::{caller, CallerQuestion};
use crate::response::{error, ok, staff_error};
use crate::routing::HomeShard;
use crate::state::AppState;

const OWN: AdminPolicy = AdminPolicy::requires(Permission::McpUse);

pub const POLICIES: &[RoutePolicy] = &[
    RoutePolicy::new(
        "GET",
        "/api/admin/mcp/approvals",
        AdminPolicy::requires(Permission::McpApprove),
    ),
    RoutePolicy::new(
        "GET",
        "/api/admin/mcp/approvals/:id",
        AdminPolicy::private_read(Permission::McpApprove),
    ),
    RoutePolicy::new(
        "POST",
        "/api/admin/mcp/approvals/:id/approve",
        AdminPolicy::destructive(Permission::McpApprove),
    ),
    RoutePolicy::new(
        "POST",
        "/api/admin/mcp/approvals/:id/refuse",
        AdminPolicy::requires(Permission::McpApprove),
    ),
    RoutePolicy::new("GET", "/api/admin/mcp/requests", OWN),
    RoutePolicy::new("GET", "/api/admin/mcp/requests/:id", OWN),
];

/// Refusals that are about the person who approves. The request goes on
/// waiting for somebody else.
const ABOUT_THE_APPROVER: &[&str] = &[
    "admin_session_required",
    "approval_done",
    "approval_expired",
    "own_account",
    "own_household",
    "own_request",
    "permission_denied",
    "step_up_required",
    "target_outranks",
];

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/admin/mcp/approvals", get(list))
        .route("/api/admin/mcp/approvals/:id", get(detail))
        .route("/api/admin/mcp/approvals/:id/approve", post(approve))
        .route("/api/admin/mcp/approvals/:id/refuse", post(refuse))
        .route("/api/admin/mcp/requests", get(own_requests))
        .route("/api/admin/mcp/requests/:id", get(own_request))
}

fn tool_of(approval: &McpApproval) -> Option<&'static Tool> {
    find_tool(Server::Staff, &approval.tool)
}

/// Whether this person holds the right that the tool itself needs.
fn may_use(staff: &Staff, approval: &McpApproval) -> bool {
    tool_of(approval)
        .and_then(|tool| tool.permission)
        .is_some_and(
            |permission| match (staff.access.scope(permission), approval.universe_id) {
                (Some(StaffScope::Everywhere), _) => true,
                (Some(StaffScope::Universes(ids)), Some(universe)) => ids.contains(&universe),
                _ => false,
            },
        )
}

async fn sole(state: &AppState, staff: &Staff) -> Result<bool, StaffError> {
    if state.router.only_shard().is_none() || staff.actor.is_mcp() {
        return Ok(false);
    }
    state.database.sole_staff_admin(staff.access.user_id).await
}

fn approval_json(state: &AppState, approval: &McpApproval, staff: &Staff, solo: bool) -> Value {
    let own = approval.user_id == staff.access.user_id;
    let (target, answers) =
        named_place(&state.router, &state.shard_id, tool_of(approval), approval);
    json!({
        "id": approval.id,
        "status": approval.status,
        "tool": approval.tool,
        "description": tool_of(approval).map(|tool| tool.description),
        "permission": approval.permission,
        "universeId": approval.universe_id,
        // Where the change is made, and whether that shard answers.
        "targetShardId": target,
        "targetAnswers": answers,
        "finishedAtUnix": approval
            .elsewhere
            .as_ref()
            .and_then(|change| change.finished_at_unix),
        "arguments": approval.arguments,
        "reason": approval.arguments.get("reason"),
        "requestedBy": approval.user_id,
        "requestedByName": approval.username,
        "client": approval.client,
        "tokenId": approval.token_id,
        "requestedAtUnix": approval.created_at_unix,
        "expiresAtUnix": approval.expires_at_unix,
        "decidedBy": approval.decided_by,
        "decidedByName": approval.decided_by_name,
        "decidedAtUnix": approval.decided_at_unix,
        "decisionReason": approval.decision_reason,
        "outcome": approval.outcome,
        "own": own,
        "mayApprove": (!own || solo) && approval.status == "waiting" && may_use(staff, approval),
    })
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ListQuery {
    status: Option<String>,
    before_id: Option<i64>,
    limit: Option<i64>,
}

async fn list(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
    Query(query): Query<ListQuery>,
) -> Response {
    let Some(scope) = staff.access.scope(Permission::McpApprove) else {
        return error(StatusCode::FORBIDDEN, "permission_denied");
    };
    let filter = McpApprovalFilter {
        status: query.status,
        user_id: None,
        before_id: query.before_id,
        limit: query.limit.unwrap_or(50),
    };
    let solo = match sole(&state, &staff).await {
        Ok(value) => value,
        Err(error) => return staff_error(error),
    };
    match state.database.mcp_approvals(&scope, &filter).await {
        Ok(approvals) => ok(json!({"approvals": approvals
            .iter()
            .map(|approval| approval_json(&state, approval, &staff, solo))
            .collect::<Vec<_>>()})),
        Err(refused) => staff_error(refused),
    }
}

async fn found(state: &AppState, staff: &Staff, id: i64) -> Result<McpApproval, StaffError> {
    let scope = staff
        .access
        .scope(Permission::McpApprove)
        .ok_or(StaffError::PermissionDenied)?;
    state.database.mcp_approval(&scope, id).await
}

/// The token behind a request, and the request to the route. `None` if either
/// is gone.
pub(crate) fn requester(approval: &McpApproval) -> Option<(StaffActor, &'static Tool, Wire)> {
    let tool = tool_of(approval).filter(|tool| tool.approvable())?;
    let arguments = approval.arguments.as_object()?;
    let wire = tool.request(arguments, i64::from(approval.user_id)).ok()?;
    let actor = StaffActor::mcp(
        approval.user_id,
        approval.token_id?,
        approval.address.clone(),
    );
    Some((actor, tool, wire))
}

async fn detail(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
    Path(id): Path<i64>,
) -> Response {
    let read = async {
        let approval = found(&state, &staff, id).await?;
        let (mut preview, mut refusal) = (Value::Null, None);
        if approval.status == "waiting" {
            // It may show what only some staff may see.
            let rehearsal = requester(&approval)
                .and_then(|(actor, tool, wire)| Some((actor.rehearsing()?, tool, wire)));
            match rehearsal {
                _ if !may_use(&staff, &approval) => {
                    refusal = Some("permission_denied".to_string());
                }
                None => refusal = Some("requester_lost_access".to_string()),
                Some((actor, tool, wire)) => {
                    match preview_of(&state, &approval, actor, tool, &wire).await? {
                        Ok(data) => preview = data,
                        Err(code) => refusal = Some(code),
                    }
                }
            }
        }
        let mut shown = approval_json(&state, &approval, &staff, sole(&state, &staff).await?);
        shown["preview"] = preview;
        shown["previewError"] = json!(refusal);
        Ok(shown)
    };
    match read.await {
        Ok(shown) => ok(shown),
        Err(refused) => staff_error(refused),
    }
}

/// What the change would do, or why that cannot be shown. The request itself can
/// be read while the shard of the change does not answer.
async fn preview_of(
    state: &AppState,
    approval: &McpApproval,
    actor: StaffActor,
    tool: &Tool,
    wire: &Wire,
) -> Result<Result<Value, String>, StaffError> {
    let place = match place_of_request(&state.router, &state.shard_id, tool, approval).await {
        Ok(place) => place,
        Err(cause) => return Ok(Err(cause.code().to_string())),
    };
    let here = place.shard_id() == state.shard_id;
    match send(state, place.shard_id(), actor, wire).await {
        Ok(answer) if answer.status.is_success() => Ok(Ok(answer.data)),
        Ok(answer) if !answer.status.is_server_error() => Ok(Err(answer.code)),
        Ok(answer) if here => Err(StaffError::Database(answer.code)),
        Err(cause) if here => Err(cause),
        Ok(_) | Err(_) => Ok(Err("shard_unavailable".to_string())),
    }
}

/// The policy in force. The first shard has the original; the copies of the
/// others count while it does not answer.
async fn policy_in_force(state: &AppState) -> Result<Policy, StaffError> {
    let mut problem = StaffError::Database("there is no MCP policy".to_string());
    for shard in state.router.shards() {
        if state.router.only_shard().is_none() && state.router.usable(shard).await.is_err() {
            continue;
        }
        match shard.database().mcp_policy().await {
            Ok(Some(policy)) => {
                return Policy::read(&policy.document).map_err(StaffError::Database)
            }
            Ok(None) => {}
            Err(cause) => problem = cause,
        }
    }
    Err(problem)
}

/// Whether the policy still lets the person who asked ask for this.
pub(crate) async fn still_wanted(
    state: &AppState,
    approval: &McpApproval,
    tool: &'static Tool,
) -> Result<bool, StaffError> {
    let universe_id = match state.database.player_universe(approval.user_id).await {
        Ok(universe_id) => universe_id,
        Err(StaffError::NotFound) => return Ok(false),
        Err(cause) => return Err(cause),
    };
    let question = CallerQuestion {
        kind: McpServerKind::Staff,
        universe_id,
        user_id: approval.user_id,
        token_id: approval.token_id,
        scopes: None,
        client: approval.client.clone(),
    };
    let caller: Caller = match caller(state, &question).await {
        Ok(Some(caller)) => caller,
        Ok(None) | Err(StaffError::NotFound) => return Ok(false),
        Err(cause) => return Err(cause),
    };
    let policy = policy_in_force(state).await?;
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs() as i64);
    let Some(arguments) = approval.arguments.as_object() else {
        return Ok(false);
    };
    Ok(judge_again(&policy, tool, &caller, arguments, now).effect != Effect::Deny)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ApproveBody {}

async fn approve(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
    home: Option<Extension<HomeShard>>,
    Path(id): Path<i64>,
    Json(ApproveBody {}): Json<ApproveBody>,
) -> Response {
    let home = home.map_or_else(
        || HomeShard {
            shard_id: state.shard_id.clone(),
            database: state.database.clone(),
        },
        |Extension(home)| home,
    );
    match carry_out(&state, &staff, &home, id).await {
        Ok(Ok((approval, answer))) => {
            let running = approval.status == "running";
            let mut response = ok(json!({
                "approval": approval_json(&state, &approval, &staff, false),
                "answer": answer,
            }));
            if running {
                // Approved, and not known to be done.
                *response.status_mut() = StatusCode::ACCEPTED;
            }
            response
        }
        Ok(Err((status, code))) => {
            (status, Json(json!({"status": "error", "error": code}))).into_response()
        }
        Err(refused) => staff_error(refused),
    }
}

type Refusal = (StatusCode, String);

async fn carry_out(
    state: &AppState,
    staff: &Staff,
    approver_home: &HomeShard,
    id: i64,
) -> Result<Result<(McpApproval, Value), Refusal>, StaffError> {
    let approval = found(state, staff, id).await?;
    match approval.status.as_str() {
        "waiting" => {}
        "expired" => return Err(StaffError::Conflict("approval_expired")),
        "running" if approval.decided_by == Some(staff.access.user_id) => {
            return Ok(carried_on(state, id).await);
        }
        "running" => return Err(StaffError::Conflict("approval_running")),
        _ => return Err(StaffError::Conflict("approval_done")),
    }
    let approver = staff.access.user_id;
    if approver == approval.user_id && !sole(state, staff).await? {
        return Err(StaffError::Conflict("own_request"));
    }
    let end = |end, outcome: String| async move {
        state
            .database
            .end_mcp_approval(id, end, Some(approver), &outcome)
            .await
    };
    let lost = || StaffError::Conflict("requester_lost_access");
    let ready = match requester(&approval) {
        Some(ready) if still_wanted(state, &approval, ready.1).await? => Some(ready),
        _ => None,
    };
    let Some((actor, tool, wire)) = ready else {
        end(McpApprovalEnd::Stopped, lost().code().to_string()).await?;
        return Err(lost());
    };
    let not_now = |code: &str| Ok(Err((StatusCode::SERVICE_UNAVAILABLE, code.to_string())));
    let place = match place_of_request(&state.router, &state.shard_id, tool, &approval).await {
        Ok(place) => place,
        // It goes on waiting.
        Err(cause) if cause.may_pass() => return not_now(cause.code()),
        Err(cause) => {
            end(McpApprovalEnd::Failed, cause.code().to_string()).await?;
            return Ok(Err((StatusCode::NOT_FOUND, cause.code().to_string())));
        }
    };
    let here = place.shard_id() == state.shard_id;
    let actor = if here {
        actor.approved(id, staff.actor.clone())
    } else {
        // Tried out first, with both people: what would be refused is refused
        // while the request still waits.
        let mut by = staff.actor.at_home();
        if approver_home.shard_id != place.shard_id() {
            by.introduce(&approver_home.database, place.database())
                .await?;
            by = by.visiting(&approver_home.shard_id, &approver_home.database);
        }
        actor.rehearsing_for(by)
    };
    let actor = actor.ok_or_else(lost)?;
    let answer = match send(state, place.shard_id(), actor, &wire).await {
        Ok(answer) if here || !answer.status.is_server_error() => answer,
        Err(cause) if here => return Err(cause),
        Ok(_) | Err(_) => return not_now("shard_unavailable"),
    };
    if answer.status.is_success() {
        if here {
            return Ok(Ok((found(state, staff, id).await?, answer.data)));
        }
        let permission = tool.permission.ok_or(StaffError::PermissionDenied)?;
        let universe_id = approver_home.database.player_universe(approver).await?;
        state
            .database
            .start_mcp_change(
                &staff.actor,
                universe_id,
                &approval,
                permission,
                place.shard_id(),
            )
            .await?;
        return Ok(carried_on(state, id).await);
    }
    if answer.code == lost().code() {
        end(McpApprovalEnd::Stopped, answer.code.clone()).await?;
    } else if answer.status.is_client_error() && !ABOUT_THE_APPROVER.contains(&answer.code.as_str())
    {
        // The player may have left this shard a moment ago.
        match place_of_request(&state.router, &state.shard_id, tool, &approval).await {
            Ok(now) if now.shard_id() != place.shard_id() => return not_now("universe_moving"),
            Err(cause) if cause.may_pass() => return not_now(cause.code()),
            _ => end(McpApprovalEnd::Failed, answer.code.clone()).await?,
        }
    }
    Ok(Err((answer.status, answer.code)))
}

/// Goes on with an approved change on another shard. What is not known to have
/// ended is shown as running; `mcp_changes::watch` looks after it.
async fn carried_on(state: &AppState, id: i64) -> Result<(McpApproval, Value), Refusal> {
    let approval = match go_on(state, id).await {
        Ok(approval) => approval,
        Err(cause) => {
            tracing::warn!(%cause, approval = id, "an approved change has not ended yet");
            state
                .database
                .mcp_approval(&StaffScope::Everywhere, id)
                .await
                .map_err(|_| {
                    (
                        StatusCode::SERVICE_UNAVAILABLE,
                        "approval_running".to_string(),
                    )
                })?
        }
    };
    match approval.status.as_str() {
        "done" | "running" => {
            let answer = approval.answer.clone().unwrap_or(Value::Null);
            Ok((approval, answer))
        }
        _ => Err((
            StatusCode::CONFLICT,
            approval.outcome.unwrap_or_else(|| "conflict".to_string()),
        )),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RefuseBody {
    reason: String,
}

async fn refuse(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
    Path(id): Path<i64>,
    Json(body): Json<RefuseBody>,
) -> Response {
    let refused = async {
        let approval = found(&state, &staff, id).await?;
        state
            .database
            .refuse_mcp_approval(&staff.actor, &approval, &body.reason)
            .await?;
        found(&state, &staff, id).await
    };
    match refused.await {
        Ok(approval) => ok(json!({"approval": approval_json(&state, &approval, &staff, false)})),
        Err(refused) => staff_error(refused),
    }
}

// ----- One's own requests, for the assistant that made them ----------------

fn request_json(approval: &McpApproval) -> Value {
    json!({
        "approvalId": approval.id,
        "status": approval.status,
        "tool": approval.tool,
        "requestedAtUnix": approval.created_at_unix,
        "expiresAtUnix": approval.expires_at_unix,
        "decidedBy": approval.decided_by,
        "decidedAtUnix": approval.decided_at_unix,
        "decisionReason": approval.decision_reason,
        "outcome": approval.outcome,
        "answer": approval.answer,
    })
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct OwnQuery {
    before_id: Option<i64>,
    limit: Option<i64>,
}

async fn own_requests(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
    Query(query): Query<OwnQuery>,
) -> Response {
    let filter = McpApprovalFilter {
        status: None,
        user_id: Some(staff.access.user_id),
        before_id: query.before_id,
        limit: query.limit.unwrap_or(20),
    };
    match state
        .database
        .mcp_approvals(&StaffScope::Everywhere, &filter)
        .await
    {
        Ok(approvals) => ok(json!({
            "requests": approvals.iter().map(request_json).collect::<Vec<_>>(),
        })),
        Err(refused) => staff_error(refused),
    }
}

async fn own_request(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
    Path(id): Path<i64>,
) -> Response {
    match state
        .database
        .mcp_approval(&StaffScope::Everywhere, id)
        .await
    {
        Ok(approval) if approval.user_id == staff.access.user_id => ok(request_json(&approval)),
        Ok(_) => staff_error(StaffError::NotFound),
        Err(refused) => staff_error(refused),
    }
}
