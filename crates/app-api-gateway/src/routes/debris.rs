use axum::extract::Path;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::auth_guard::AuthUser;
use crate::authorization::{effective_numeric_user_id, rule, ActorPolicy, RouteAuthorization};
use crate::response::{not_implemented, success};

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct DebrisField {
    id: i64,
    galaxy: i32,
    system: i32,
    position: i32,
    metal: i64,
    crystal: i64,
    deuterium: i64,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct DebrisSearchRequest {
    galaxy: Option<i32>,
    system: Option<i32>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ClaimDebrisRequest {
    collector_id: Option<i64>,
}

pub const POLICIES: &[RouteAuthorization] = &[
    rule!("GET", "/api/debris", ActorPolicy::Player),
    rule!("GET", "/api/debris/:id", ActorPolicy::Player),
    rule!("POST", "/api/debris/:id/claim", ActorPolicy::Player),
    rule!("GET", "/api/debris/claims/my", ActorPolicy::Player),
    rule!(
        "GET",
        "/api/debris/location/:galaxy/:system/:position",
        ActorPolicy::Player
    ),
    rule!("POST", "/api/debris/search", ActorPolicy::Player),
    rule!("GET", "/api/debris/system/stats", ActorPolicy::Player),
    rule!("POST", "/api/debris/generate", ActorPolicy::Player),
];

pub fn router() -> Router {
    Router::new()
        .route("/api/debris", get(list_debris_handler))
        .route("/api/debris/system/stats", get(system_stats_handler))
        .route("/api/debris/claims/my", get(my_claims_handler))
        .route("/api/debris/generate", post(generate_debris_handler))
        .route("/api/debris/search", post(search_debris_handler))
        .route("/api/debris/:id/claim", post(claim_debris_handler))
        .route("/api/debris/:id", get(debris_by_id_handler))
        .route(
            "/api/debris/location/:galaxy/:system/:position",
            get(location_debris_handler),
        )
}

async fn list_debris_handler() -> Response {
    success(vec![
        sample_debris(11, 1, 120, 7),
        sample_debris(12, 1, 121, 5),
    ])
}

async fn search_debris_handler(Json(payload): Json<DebrisSearchRequest>) -> Response {
    let mut data = vec![sample_debris(11, 1, 120, 7), sample_debris(12, 1, 121, 5)];
    if let Some(galaxy) = payload.galaxy {
        data.retain(|field| field.galaxy == galaxy);
    }
    if let Some(system) = payload.system {
        data.retain(|field| field.system == system);
    }
    success(data)
}

async fn location_debris_handler(
    Path((galaxy, system, position)): Path<(i32, i32, i32)>,
) -> Response {
    success(vec![sample_debris(21, galaxy, system, position)])
}

async fn debris_by_id_handler(Path(id): Path<i64>) -> Response {
    success(sample_debris_from_id(id))
}

async fn generate_debris_handler() -> Response {
    not_implemented("Generating debris is not available yet")
}

async fn system_stats_handler() -> Response {
    success(json!({
        "trackedFields": 2,
        "totalMetal": 50_000i64,
        "totalCrystal": 24_000i64,
        "totalDeuterium": 8_000i64,
        "claimableFields": 2
    }))
}

async fn claim_debris_handler(
    AuthUser(user): AuthUser,
    Path(_id): Path<i64>,
    Json(payload): Json<ClaimDebrisRequest>,
) -> Response {
    if let Err(rejection) = effective_numeric_user_id(&user, payload.collector_id) {
        return rejection.into_response();
    }
    not_implemented("Claiming debris is not available yet")
}

async fn my_claims_handler(AuthUser(user): AuthUser) -> Response {
    let collector_id = match effective_numeric_user_id(&user, None) {
        Ok(user_id) => user_id,
        Err(rejection) => return rejection.into_response(),
    };
    success(vec![
        json!({
            "claimId": 101,
            "debrisId": 11,
            "collectorId": collector_id,
            "claimedAtUnix": 1_700_000_001i64
        }),
        json!({
            "claimId": 102,
            "debrisId": 12,
            "collectorId": collector_id,
            "claimedAtUnix": 1_700_000_002i64
        }),
    ])
}

fn sample_debris(id: i64, galaxy: i32, system: i32, position: i32) -> DebrisField {
    DebrisField {
        id,
        galaxy,
        system,
        position,
        metal: 25_000,
        crystal: 12_000,
        deuterium: 4_000,
    }
}

fn sample_debris_from_id(id: i64) -> DebrisField {
    let normalized = id.abs().max(1);
    let galaxy = ((normalized % 9) + 1) as i32;
    let system = 100 + (normalized % 400) as i32;
    let position = ((normalized % 15) + 1) as i32;
    sample_debris(normalized, galaxy, system, position)
}
