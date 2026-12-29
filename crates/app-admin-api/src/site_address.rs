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

// The player web process also runs on the shared proxy network, where its
// metrics listener is disabled. Publish only this fixed snapshot during the
// existing internal policy poll. Telemetry never drives enforcement or access.
type Snapshot = (std::time::Instant, [u64; 8]);
static LAST: std::sync::Mutex<Option<Snapshot>> = std::sync::Mutex::new(None);
static REPORTS: platform_observability::metrics::Counter =
    platform_observability::metrics::Counter::new(
        "universus_scanner_reports_total",
        "Aggregate scanner reports received",
        &[],
    );

fn parse_counts(raw: &str) -> Option<[u64; 8]> {
    let mut fields = raw.split(',');
    let mut counts = [0; 8];
    for count in &mut counts {
        *count = fields.next()?.parse().ok()?;
    }
    fields.next().is_none().then_some(counts)
}

pub(crate) fn scanner_counts() -> Option<serde_json::Value> {
    let (at, [path, agent, anonymous, denied, blocks, unusual, geo, trusted]) =
        (*LAST.lock().ok()?)?;
    (at.elapsed().as_secs() < 90).then(|| {
        json!({
            "path":path, "agent":agent, "anonymous":anonymous, "denied":denied, "blocks":blocks,"unusual":unusual,"geo":geo,"trusted":trusted!=0
        })
    })
}

pub(crate) async fn digest(
    State(state): State<AppState>,
    headers: axum::http::HeaderMap,
) -> Response {
    if headers.contains_key("x-scanner-policy") {
        let Ok(rows) = state.database.settings(Some("scanner_guard")).await else {
            return error(StatusCode::SERVICE_UNAVAILABLE, "settings_unavailable");
        };
        if let Some(counts) = headers
            .get("x-scanner-counts")
            .and_then(|v| v.to_str().ok())
            .and_then(parse_counts)
        {
            *LAST.lock().unwrap_or_else(|e| e.into_inner()) =
                Some((std::time::Instant::now(), counts));
            REPORTS.add(&[], 1);
        }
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

#[test]
fn aggregate_snapshot_is_exact_and_expires() {
    assert_eq!(
        parse_counts("1,2,3,4,5,6,7,1"),
        Some([1, 2, 3, 4, 5, 6, 7, 1])
    );
    for bad in ["1,2,3,4", "1,2,3,4,5,6", "1,-2,3,4,5", "1,2,3,4,agent"] {
        assert!(parse_counts(bad).is_none());
    }
    let now = std::time::Instant::now();
    *LAST.lock().unwrap() = Some((now, [1, 2, 3, 4, 5, 6, 7, 1]));
    assert_eq!(scanner_counts().unwrap()["blocks"], 5);
    *LAST.lock().unwrap() = Some((now - std::time::Duration::from_secs(91), [0; 8]));
    assert!(scanner_counts().is_none());
    *LAST.lock().unwrap() = None;
}
