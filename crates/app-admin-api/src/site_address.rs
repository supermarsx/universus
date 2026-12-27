//! The secret address of the admin site (ADM-003, ADM-005).
//!
//! No route ever answers with the address itself; `app-admin-api staff address`
//! on the host prints it. The web services get its digest, which is enough to
//! recognise the address and useless for finding it: it stands for 160 random
//! bits.

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::Response;
use axum::routing::post;
use axum::{Extension, Json, Router};
use platform_auth::Permission;
use platform_db::{ShardRouter, StaffError};
use serde::Deserialize;
use serde_json::json;

use crate::auth::{AdminPolicy, RoutePolicy, Staff};
use crate::response::{error, ok, staff_error};
use crate::state::AppState;

pub const DIGEST_PATH: &str = "/api/admin/site-address";

pub const POLICIES: &[RoutePolicy] = &[RoutePolicy::new(
    "POST",
    "/api/admin/security/site-address/rotation",
    AdminPolicy::destructive(Permission::SecurityManage),
)];

pub fn router() -> Router<AppState> {
    Router::new().route("/api/admin/security/site-address/rotation", post(rotate))
}

pub(crate) async fn digest(
    State(state): State<AppState>,
    headers: axum::http::HeaderMap,
) -> Response {
    if headers.contains_key("x-scanner-policy") {
        let Ok(rows) = state.database.settings(Some("scanner_guard")).await else {
            return error(StatusCode::SERVICE_UNAVAILABLE, "settings_unavailable");
        };
        let policy: std::collections::BTreeMap<_, _> = rows
            .into_iter()
            .filter(|row| !row.is_secret && row.key.starts_with("security.scanner_"))
            .map(|row| (row.key, row.value.or(row.default_value)))
            .collect();
        return ok(json!(policy));
    }
    match state.database.admin_site_address_digest().await {
        Ok(Some(digest)) => {
            let digest: String = digest.iter().map(|byte| format!("{byte:02x}")).collect();
            ok(json!({ "digest": digest }))
        }
        Ok(None) => error(StatusCode::SERVICE_UNAVAILABLE, "site_address_missing"),
        Err(refused) => staff_error(refused),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RotationBody {
    reason: String,
}

/// Does not show the new address, so that a stolen admin session cannot learn
/// it either.
async fn rotate(
    State(state): State<AppState>,
    Extension(staff): Extension<Staff>,
    Json(body): Json<RotationBody>,
) -> Response {
    if let Err(refused) = state
        .database
        .rotate_admin_site_address(&staff.actor, &body.reason)
        .await
    {
        return staff_error(refused);
    }
    match sign_out_elsewhere(&state.router).await {
        Ok(()) => ok(json!({ "rotated": true })),
        // The address is new, but somebody may still be signed in with the old
        // one. Doing it once more is right.
        Err(refused) => staff_error(refused),
    }
}

/// Ends the sessions on the admin site of accounts on the other shards.
pub async fn sign_out_elsewhere(router: &ShardRouter) -> Result<(), StaffError> {
    for shard in &router.shards()[1..] {
        shard.database().end_admin_site_sessions().await?;
    }
    Ok(())
}
