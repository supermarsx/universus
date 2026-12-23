//! E-mails and text messages that could not be delivered (DLV-009). Staff see
//! that one failed and why, never its text or where it was going.

use axum::extract::rejection::JsonRejection;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::Response;
use axum::routing::{get, post};
use axum::{Extension, Json, Router};
use platform_auth::Permission;
use platform_db::{CommunicationChannel, DeadCommunicationFilter};
use serde::Deserialize;
use serde_json::json;

use crate::auth::{AdminPolicy, RoutePolicy, Staff};
use crate::response::{error, ok, staff_error};
use crate::state::AppState;

const MAX_REASON: usize = 500;

pub const POLICIES: &[RoutePolicy] = &[
    RoutePolicy::new(
        "GET",
        "/api/admin/deliveries/dead",
        AdminPolicy::requires(Permission::MonitoringRead),
    ),
    RoutePolicy::new(
        "POST",
        "/api/admin/deliveries/dead/:id/requeue",
        AdminPolicy::destructive(Permission::MonitoringWrite),
    ),
];

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/admin/deliveries/dead", get(list))
        .route("/api/admin/deliveries/dead/:id/requeue", post(requeue))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ListQuery {
    channel: Option<String>,
    before_id: Option<i64>,
    limit: Option<i64>,
}

async fn list(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
    Query(query): Query<ListQuery>,
) -> Response {
    let Some(scope) = staff.access.scope(Permission::MonitoringRead) else {
        return error(StatusCode::FORBIDDEN, "permission_denied");
    };
    let channel = match query.channel.as_deref() {
        None => None,
        Some("email") => Some(CommunicationChannel::Email),
        Some("sms") => Some(CommunicationChannel::Sms),
        Some(_) => return error(StatusCode::BAD_REQUEST, "channel"),
    };
    let filter = DeadCommunicationFilter {
        channel,
        before_id: query.before_id,
        limit: query.limit.unwrap_or(50),
    };
    match state.database.dead_communications(&scope, &filter).await {
        Ok(messages) => ok(json!({
            "messages": messages.iter().map(|message| json!({
                "id": message.id,
                "universeId": message.universe_id,
                "userId": message.user_id,
                "channel": message.channel,
                "category": message.category,
                "template": message.template,
                "attempts": message.attempts,
                "failure": message.failure,
                "createdAtUnix": message.created_at_unix,
                "failedAtUnix": message.failed_at_unix,
                "requeuedBefore": message.requeued_before,
                "expired": message.expired,
            })).collect::<Vec<_>>()
        })),
        Err(refused) => staff_error(refused),
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct RequeueBody {
    universe_id: i64,
    reason: String,
}

/// The change checks the permission again for the universe of the message, and
/// that it is dead, not too old, and was never queued again before.
async fn requeue(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
    Path(id): Path<i64>,
    body: Result<Json<RequeueBody>, JsonRejection>,
) -> Response {
    let Ok(Json(body)) = body else {
        return error(StatusCode::BAD_REQUEST, "invalid_body");
    };
    if body.reason.chars().count() > MAX_REASON {
        return error(StatusCode::BAD_REQUEST, "reason_too_long");
    }
    let Some(key) = state.evidence_key.as_ref() else {
        tracing::error!("COMMUNICATION_EVIDENCE_HMAC_KEY_BASE64 is not set for the admin API");
        return error(StatusCode::SERVICE_UNAVAILABLE, "deliveries_not_configured");
    };
    match state
        .database
        .requeue_dead_communication(&staff.actor, body.universe_id, id, &body.reason, key)
        .await
    {
        Ok(()) => ok(json!({"id": id, "state": "pending"})),
        Err(refused) => staff_error(refused),
    }
}
