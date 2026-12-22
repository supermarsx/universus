use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::response::Response;
use axum::routing::get;
use axum::{Extension, Router};
use platform_auth::Permission;
use platform_db::StaffAuditFilter;
use serde::Deserialize;
use serde_json::json;

use crate::auth::{AdminPolicy, RoutePolicy, Staff};
use crate::response::{error, ok, staff_error};
use crate::state::AppState;

pub const POLICIES: &[RoutePolicy] = &[RoutePolicy::new(
    "GET",
    "/api/admin/audit",
    AdminPolicy::private_read(Permission::AuditRead),
)];

pub fn router() -> Router<AppState> {
    Router::new().route("/api/admin/audit", get(search))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct AuditQuery {
    actor_user_id: Option<i32>,
    action: Option<String>,
    target_type: Option<String>,
    target_id: Option<String>,
    from_unix: Option<i64>,
    until_unix: Option<i64>,
    before_id: Option<i64>,
    limit: Option<i64>,
}

async fn search(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
    Query(query): Query<AuditQuery>,
) -> Response {
    let Some(scope) = staff.access.scope(Permission::AuditRead) else {
        return error(StatusCode::FORBIDDEN, "permission_denied");
    };
    let filter = StaffAuditFilter {
        actor_user_id: query.actor_user_id,
        action: query.action,
        target_type: query.target_type,
        target_id: query.target_id,
        from_unix: query.from_unix,
        until_unix: query.until_unix,
        before_id: query.before_id,
        limit: query.limit.unwrap_or(50),
    };
    match state.database.search_staff_audit(&scope, &filter).await {
        Ok(entries) => ok(json!({
            "entries": entries.iter().map(|entry| json!({
                "id": entry.id,
                "occurredAtUnix": entry.occurred_at_unix,
                "source": entry.source,
                "actorUserId": entry.actor_user_id,
                "actorName": entry.actor_name,
                "actorRoles": entry.actor_roles,
                "action": entry.action,
                "targetType": entry.target_type,
                "targetId": entry.target_id,
                "universeId": entry.universe_id,
                "reason": entry.reason,
                "before": entry.before,
                "after": entry.after,
                "result": entry.result,
                "refusal": entry.refusal,
                "clientAddress": entry.client_address,
            })).collect::<Vec<_>>()
        })),
        Err(refused) => staff_error(refused),
    }
}
