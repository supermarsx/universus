//! Scoped staff rooms are available to active interactive admin sessions only.
use crate::{
    auth::{AdminPolicy, RoutePolicy, Staff},
    response::{ok, staff_error},
    state::AppState,
};
use axum::{
    extract::{Path, Query, State},
    response::Response,
    routing::get,
    Extension, Json, Router,
};
use platform_auth::Permission;
use platform_db::StaffError;
use serde::Deserialize;
use serde_json::Value;

const CHAT: AdminPolicy = AdminPolicy::requires(Permission::StaffChat);
pub const POLICIES: &[RoutePolicy] = &[
    RoutePolicy::new("GET", "/api/admin/chat/channels", CHAT),
    RoutePolicy::new(
        "POST",
        "/api/admin/chat/channels",
        AdminPolicy::requires(Permission::AdminManage),
    ),
    RoutePolicy::new("GET", "/api/admin/chat/channels/:id/lines", CHAT),
    RoutePolicy::new("POST", "/api/admin/chat/channels/:id/lines", CHAT),
];
pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/admin/chat/channels", get(list).post(create))
        .route(
            "/api/admin/chat/channels/:id/lines",
            get(history).post(send),
        )
}

fn answer(result: Result<Value, StaffError>) -> Response {
    result.map_or_else(staff_error, ok)
}

async fn list(State(state): State<AppState>, Extension(staff): Extension<Staff>) -> Response {
    if staff.actor.is_mcp() {
        return staff_error(StaffError::PermissionDenied);
    }
    answer(state.database.staff_channels(&staff.access).await)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct NewChannel {
    universe_id: i64,
    name: String,
    #[serde(default)]
    command_id: String,
}
async fn create(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
    Json(body): Json<NewChannel>,
) -> Response {
    answer(
        state
            .database
            .create_staff_channel(&staff.actor, body.universe_id, &body.name, &body.command_id)
            .await,
    )
}

#[derive(Deserialize, Default)]
struct Cursor {
    #[serde(default)]
    after: i64,
}
async fn history(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
    Path(id): Path<i64>,
    Query(query): Query<Cursor>,
) -> Response {
    if staff.actor.is_mcp() {
        return staff_error(StaffError::PermissionDenied);
    }
    answer(
        state
            .database
            .staff_lines(&staff.access, id, query.after)
            .await,
    )
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Message {
    text: String,
    #[serde(default)]
    command_id: String,
}
async fn send(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
    Path(id): Path<i64>,
    Json(body): Json<Message>,
) -> Response {
    answer(
        state
            .database
            .send_staff_line(&staff.actor, id, &body.text, &body.command_id)
            .await,
    )
}
