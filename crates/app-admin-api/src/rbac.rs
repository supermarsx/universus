//! Roles, and who holds them (RBA-003 to RBA-011).

use axum::extract::{Path, State};
use axum::response::Response;
use axum::routing::{delete, get, post, put};
use axum::{Extension, Json, Router};
use platform_auth::Permission;
use platform_db::{StaffError, StaffGrantInput, StaffRoleInput};
use serde::Deserialize;
use serde_json::json;

use crate::auth::{AdminPolicy, RoutePolicy, Staff};
use crate::response::{ok, staff_error};
use crate::state::AppState;

const READ: AdminPolicy = AdminPolicy::requires(Permission::AdminManage);
const CHANGE: AdminPolicy = AdminPolicy::destructive(Permission::AdminManage);

pub const POLICIES: &[RoutePolicy] = &[
    RoutePolicy::new("GET", "/api/admin/permissions", READ),
    RoutePolicy::new("GET", "/api/admin/roles", READ),
    RoutePolicy::new("POST", "/api/admin/roles", CHANGE),
    RoutePolicy::new("PUT", "/api/admin/roles/:role_id", CHANGE),
    RoutePolicy::new("DELETE", "/api/admin/roles/:role_id", CHANGE),
    RoutePolicy::new("GET", "/api/admin/staff", READ),
    RoutePolicy::new("POST", "/api/admin/staff/:user_id/roles", CHANGE),
    RoutePolicy::new(
        "DELETE",
        "/api/admin/staff/:user_id/roles/:grant_id",
        CHANGE,
    ),
    RoutePolicy::new("POST", "/api/admin/staff/:user_id/activation-code", CHANGE),
];

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/admin/permissions", get(list_permissions))
        .route("/api/admin/roles", get(list_roles).post(create_role))
        .route(
            "/api/admin/roles/:role_id",
            put(update_role).delete(delete_role),
        )
        .route("/api/admin/staff", get(list_staff))
        .route("/api/admin/staff/:user_id/roles", post(grant_role))
        .route(
            "/api/admin/staff/:user_id/roles/:grant_id",
            delete(revoke_role),
        )
        .route(
            "/api/admin/staff/:user_id/activation-code",
            post(issue_activation_code),
        )
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Reason {
    reason: String,
}

/// To copy a role, send the permissions of the original under a new name.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct RoleBody {
    name: String,
    description: Option<String>,
    permissions: Vec<String>,
    reason: String,
}

impl RoleBody {
    fn split(self) -> (StaffRoleInput, String) {
        let role = StaffRoleInput {
            name: self.name,
            description: self.description,
            permissions: self.permissions,
        };
        (role, self.reason)
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct GrantBody {
    role_id: i32,
    universe_id: Option<i64>,
    expires_at_unix: Option<i64>,
    reason: String,
}

async fn list_permissions() -> Response {
    let names: Vec<_> = Permission::ALL
        .iter()
        .filter(|known| **known != Permission::UserVerifyEmail)
        .map(|known| known.as_str())
        .collect();
    ok(json!({ "permissions": names }))
}

async fn list_roles(State(state): State<AppState>) -> Response {
    match state.database.list_staff_roles().await {
        Ok(roles) => ok(json!({
            "roles": roles.iter().map(|role| json!({
                "id": role.id,
                "name": role.name,
                "description": role.description,
                "isDefault": role.is_default,
                "permissions": role.permissions,
                "holders": role.holders,
            })).collect::<Vec<_>>()
        })),
        Err(error) => staff_error(error),
    }
}

async fn create_role(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
    Json(body): Json<RoleBody>,
) -> Response {
    let (role, reason) = body.split();
    match state
        .database
        .create_staff_role(&staff.actor, &role, &reason)
        .await
    {
        Ok(id) => ok(json!({ "id": id })),
        Err(error) => staff_error(error),
    }
}

async fn update_role(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
    Path(role_id): Path<i32>,
    Json(body): Json<RoleBody>,
) -> Response {
    let (role, reason) = body.split();
    match state
        .database
        .update_staff_role(&staff.actor, role_id, &role, &reason)
        .await
    {
        Ok(()) => ok(json!({ "id": role_id })),
        Err(error) => staff_error(error),
    }
}

async fn delete_role(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
    Path(role_id): Path<i32>,
    Json(body): Json<Reason>,
) -> Response {
    match state
        .database
        .delete_staff_role(&staff.actor, role_id, &body.reason)
        .await
    {
        Ok(()) => ok(json!({ "id": role_id })),
        Err(error) => staff_error(error),
    }
}

async fn list_staff(State(state): State<AppState>) -> Response {
    match state.database.list_staff_grants().await {
        Ok(grants) => ok(json!({
            "grants": grants.iter().map(|grant| json!({
                "id": grant.id,
                "userId": grant.user_id,
                "username": grant.username,
                "roleId": grant.role_id,
                "role": grant.role,
                "universeId": grant.universe_id,
                "expiresAtUnix": grant.expires_at_unix,
                "expired": grant.expired,
                "grantedBy": grant.granted_by,
                "grantedAtUnix": grant.granted_at_unix,
                "reason": grant.reason,
                "secondFactorApproved": grant.factor_approved,
            })).collect::<Vec<_>>()
        })),
        Err(error) => staff_error(error),
    }
}

async fn grant_role(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
    Path(user_id): Path<i32>,
    Json(body): Json<GrantBody>,
) -> Response {
    let grant = StaffGrantInput {
        user_id,
        role_id: body.role_id,
        universe_id: body.universe_id,
        expires_at_unix: body.expires_at_unix,
        reason: body.reason,
    };
    // The universe may be on another shard than the account.
    let elsewhere = match body.universe_id {
        Some(id) => match state.router.shard_of_universe(id).await {
            Ok(place) => place.is_some_and(|shard| shard.shard_id() != state.shard_id),
            Err(cause) => return staff_error(StaffError::Database(cause.to_string())),
        },
        None => false,
    };
    match state
        .database
        .grant_staff_role_for(&staff.actor, &grant, elsewhere)
        .await
    {
        Ok(id) => ok(json!({ "id": id })),
        Err(error) => staff_error(error),
    }
}

async fn revoke_role(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
    Path((user_id, grant_id)): Path<(i32, i64)>,
    Json(body): Json<Reason>,
) -> Response {
    match state
        .database
        .revoke_staff_role(&staff.actor, user_id, grant_id, &body.reason)
        .await
    {
        Ok(()) => ok(json!({ "id": grant_id })),
        Err(error) => staff_error(error),
    }
}

/// The code is shown in this answer only.
async fn issue_activation_code(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
    Path(user_id): Path<i32>,
    Json(body): Json<Reason>,
) -> Response {
    match state
        .database
        .issue_staff_activation_code(&staff.actor, user_id, &body.reason)
        .await
    {
        Ok(code) => ok(json!({ "code": code })),
        Err(error) => staff_error(error),
    }
}
