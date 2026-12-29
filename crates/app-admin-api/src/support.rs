//! A scoped inbox with step-up and audited, idempotent staff responses.
use crate::auth::{AdminPolicy, RoutePolicy, Staff};
use crate::commands::change;
use crate::response::{ok, staff_error};
use crate::state::AppState;
use axum::{
    extract::{Path, Query, State},
    response::Response,
    routing::{get, post},
    Extension, Json, Router,
};
use platform_auth::Permission;
use platform_db::{StaffChange, StaffError};
use serde::Deserialize;
use serde_json::{json, Value};

pub const POLICIES: &[RoutePolicy] = &[
    RoutePolicy::new(
        "GET",
        "/api/admin/support/cases",
        AdminPolicy::requires(Permission::PrivacyManage),
    ),
    RoutePolicy::new(
        "POST",
        "/api/admin/support/cases/:id",
        AdminPolicy::destructive(Permission::PrivacyManage),
    ),
];
pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/admin/support/cases", get(list))
        .route("/api/admin/support/cases/:id", post(answer))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Scope {
    universe_id: i64,
    status: Option<String>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Reply {
    universe_id: i64,
    status: String,
    #[serde(default)]
    response: String,
}

fn require(staff: &Staff, universe: i64) -> Result<(), StaffError> {
    if staff.actor.is_mcp() || !staff.access.allows_in(Permission::PrivacyManage, universe) {
        return Err(StaffError::PermissionDenied);
    }
    Ok(())
}

async fn list(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
    Query(scope): Query<Scope>,
) -> Response {
    if let Err(error) = require(&staff, scope.universe_id) {
        return staff_error(error);
    }
    match state
        .database
        .staff_support_cases_for(
            scope.universe_id,
            scope.status.as_deref(),
            None,
            staff.actor.user_id(),
        )
        .await
    {
        Ok(cases) => ok(json!({"cases":cases})),
        Err(error) => staff_error(error),
    }
}

async fn answer(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
    Path(id): Path<i64>,
    Json(body): Json<Value>,
) -> Response {
    let result = async {
        let saved = change(&state.database, &staff.actor, body, |input: Reply| {
            require(&staff, input.universe_id)?;
            Ok(StaffChange::AnswerSupport {
                id,
                universe_id: input.universe_id,
                status: input.status,
                response: input.response,
            })
        })
        .await?;
        let universe = saved["universeId"].as_i64().ok_or(StaffError::NotFound)?;
        let case = state
            .database
            .staff_support_cases_for(universe, None, Some(id), staff.actor.user_id())
            .await?
            .pop()
            .ok_or(StaffError::NotFound)?;
        Ok(json!({"case":case}))
    }
    .await;
    match result {
        Ok(data) => ok(data),
        Err(error) => staff_error(error),
    }
}
