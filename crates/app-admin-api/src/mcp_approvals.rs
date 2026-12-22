//! Requests of staff assistants that wait for another member of staff
//! (MCP-011).
//!
//! An approved request goes through the route of its tool, in this process, for
//! the person who asked. `platform_db::StaffAction` checks both people in the
//! transaction of the change and marks the request as done there, so that it
//! happens once.

use std::time::{SystemTime, UNIX_EPOCH};

use axum::body::Body;
use axum::extract::{Path, Query, State};
use axum::http::{header, Request, StatusCode};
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
use tower::ServiceExt;

use crate::auth::{AdminPolicy, RoutePolicy, Staff};
use crate::mcp_policy::{caller, CallerQuestion};
use crate::response::{error, ok, staff_error};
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

fn approval_json(approval: &McpApproval, staff: &Staff) -> Value {
    let own = approval.user_id == staff.access.user_id;
    json!({
        "id": approval.id,
        "status": approval.status,
        "tool": approval.tool,
        "description": tool_of(approval).map(|tool| tool.description),
        "permission": approval.permission,
        "universeId": approval.universe_id,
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
        "mayApprove": !own && approval.status == "waiting" && may_use(staff, approval),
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
    match state.database.mcp_approvals(&scope, &filter).await {
        Ok(approvals) => ok(json!({"approvals": approvals
            .iter()
            .map(|approval| approval_json(approval, &staff))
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

/// What the route of a tool answered.
struct Answer {
    status: StatusCode,
    data: Value,
    code: String,
}

/// Sends the request of a tool through this API for the owner of a token.
async fn send(state: &AppState, actor: StaffActor, wire: &Wire) -> Result<Answer, StaffError> {
    let broken = |cause: String| StaffError::Database(format!("a tool could not run: {cause}"));
    let mut request = Request::builder()
        .method(wire.method)
        .uri(&wire.target)
        .header(header::CONTENT_TYPE, "application/json")
        .body(match &wire.body {
            Some(body) => Body::from(body.to_string()),
            None => Body::empty(),
        })
        .map_err(|cause| broken(cause.to_string()))?;
    request.extensions_mut().insert(actor);
    let response = match crate::build_router(state.clone()).oneshot(request).await {
        Ok(response) => response,
        Err(never) => match never {},
    };
    let status = response.status();
    let bytes = hyper::body::to_bytes(response.into_body())
        .await
        .map_err(|cause| broken(cause.to_string()))?;
    let mut body: Value =
        serde_json::from_slice(&bytes).map_err(|cause| broken(cause.to_string()))?;
    Ok(Answer {
        status,
        data: body["data"].take(),
        code: body["error"].as_str().unwrap_or_default().to_string(),
    })
}

/// The token behind a request, and the request to the route. `None` if either
/// is gone.
fn requester(approval: &McpApproval) -> Option<(StaffActor, &'static Tool, Wire)> {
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
            let rehearsal =
                requester(&approval).and_then(|(actor, _, wire)| Some((actor.rehearsing()?, wire)));
            match rehearsal {
                _ if !may_use(&staff, &approval) => {
                    refusal = Some("permission_denied".to_string());
                }
                None => refusal = Some("requester_lost_access".to_string()),
                Some((actor, wire)) => {
                    let answer = send(&state, actor, &wire).await?;
                    if answer.status.is_success() {
                        preview = answer.data;
                    } else if answer.status.is_server_error() {
                        return Err(StaffError::Database(answer.code));
                    } else {
                        refusal = Some(answer.code);
                    }
                }
            }
        }
        let mut shown = approval_json(&approval, &staff);
        shown["preview"] = preview;
        shown["previewError"] = json!(refusal);
        Ok(shown)
    };
    match read.await {
        Ok(shown) => ok(shown),
        Err(refused) => staff_error(refused),
    }
}

/// Whether the policy still lets the person who asked ask for this.
async fn still_wanted(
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
    let policy = state
        .database
        .mcp_policy()
        .await?
        .ok_or_else(|| StaffError::Database("there is no MCP policy".to_string()))?;
    let policy = Policy::read(&policy.document).map_err(StaffError::Database)?;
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
    Path(id): Path<i64>,
    Json(ApproveBody {}): Json<ApproveBody>,
) -> Response {
    match carry_out(&state, &staff, id).await {
        Ok(Ok((approval, answer))) => ok(json!({
            "approval": approval_json(&approval, &staff),
            "answer": answer,
        })),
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
    id: i64,
) -> Result<Result<(McpApproval, Value), Refusal>, StaffError> {
    let approval = found(state, staff, id).await?;
    match approval.status.as_str() {
        "waiting" => {}
        "expired" => return Err(StaffError::Conflict("approval_expired")),
        _ => return Err(StaffError::Conflict("approval_done")),
    }
    let approver = staff.access.user_id;
    if approver == approval.user_id {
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
        Some((actor, tool, wire)) if still_wanted(state, &approval, tool).await? => {
            actor.approved(id, staff.actor.clone()).zip(Some(wire))
        }
        _ => None,
    };
    let Some((actor, wire)) = ready else {
        end(McpApprovalEnd::Stopped, lost().code().to_string()).await?;
        return Err(lost());
    };
    let answer = send(state, actor, &wire).await?;
    if answer.status.is_success() {
        return Ok(Ok((found(state, staff, id).await?, answer.data)));
    }
    if answer.code == lost().code() {
        end(McpApprovalEnd::Stopped, answer.code.clone()).await?;
    } else if answer.status.is_client_error() && !ABOUT_THE_APPROVER.contains(&answer.code.as_str())
    {
        end(McpApprovalEnd::Failed, answer.code.clone()).await?;
    }
    Ok(Err((answer.status, answer.code)))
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
        Ok(approval) => ok(json!({"approval": approval_json(&approval, &staff)})),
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
