//! Interplanetary missiles: preview, launch, flights and reports. Someone
//! else's report answers 404, like one that does not exist.

use axum::extract::{Path, Query};
use axum::response::Response;
use axum::routing::{get, post};
use axum::{Extension, Router};
use platform_db::{
    Database, FleetWriteError, MissileAttackRow, MissileLaunchInput, MissileReportRow,
};
use serde::Deserialize;

use crate::auth_guard::AuthUser;
use crate::authorization::{rule, ActorPolicy, RouteAuthorization};
use crate::order_body::OrderBody;
use crate::response::{bad_request, conflict, not_found, service_unavailable, success};

const DEFAULT_PAGE: i64 = 25;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct MissileRequest {
    /// Needed to launch. A preview changes nothing and may leave it out.
    #[serde(default)]
    command_id: String,
    origin_planet_id: String,
    target_galaxy: i32,
    target_system: i32,
    target_position: i32,
    missiles: i64,
    #[serde(default)]
    primary_target: Option<String>,
}

#[derive(Debug, Deserialize)]
struct PageQuery {
    /// Id of the last report of the previous page.
    before: Option<i32>,
    limit: Option<i64>,
}

pub const POLICIES: &[RouteAuthorization] = &[
    rule!("GET", "/api/missiles", ActorPolicy::Player),
    rule!("POST", "/api/missiles/launch", ActorPolicy::Player),
    rule!("POST", "/api/missiles/preview", ActorPolicy::Player),
    rule!("GET", "/api/missiles/reports", ActorPolicy::Player),
    rule!(
        "GET",
        "/api/missiles/reports/:report_id",
        ActorPolicy::Player
    ),
];

pub fn router() -> Router {
    Router::new()
        .route("/api/missiles", get(in_flight_handler))
        .route("/api/missiles/launch", post(launch_handler))
        .route("/api/missiles/preview", post(preview_handler))
        .route("/api/missiles/reports", get(list_reports_handler))
        .route("/api/missiles/reports/:report_id", get(get_report_handler))
}

async fn in_flight_handler(
    AuthUser(user): AuthUser,
    Extension(database): Extension<Option<Database>>,
) -> Response {
    let Some(database) = database else {
        return unavailable();
    };
    let Some(universe_id) = user.universe_id else {
        return universe_required();
    };
    match database
        .missiles_in_flight(&user.user_id, universe_id)
        .await
    {
        Ok(attacks) => success(attacks.iter().map(attack_payload).collect::<Vec<_>>()),
        Err(error) => failed(&error),
    }
}

async fn preview_handler(
    AuthUser(user): AuthUser,
    Extension(database): Extension<Option<Database>>,
    OrderBody(request): OrderBody<MissileRequest>,
) -> Response {
    let Some(database) = database else {
        return unavailable();
    };
    let Some(universe_id) = user.universe_id else {
        return universe_required();
    };
    match database
        .preview_missiles(launch_input(user.user_id, universe_id, request))
        .await
    {
        Ok(preview) => success(serde_json::json!({
            "now": preview.now_unix,
            "arrivesAt": preview.arrives_at_unix,
            "durationSeconds": preview.duration_seconds,
            "distanceSystems": preview.distance_systems,
            "rangeSystems": preview.range_systems,
            "missilesAvailable": preview.missiles_available
        })),
        Err(error) => refused(error),
    }
}

async fn launch_handler(
    AuthUser(user): AuthUser,
    Extension(database): Extension<Option<Database>>,
    OrderBody(request): OrderBody<MissileRequest>,
) -> Response {
    let Some(database) = database else {
        return unavailable();
    };
    let Some(universe_id) = user.universe_id else {
        return universe_required();
    };
    match database
        .launch_missiles(launch_input(user.user_id, universe_id, request))
        .await
    {
        Ok(result) => success(serde_json::json!({
            "accepted": true,
            "idempotentReplay": result.idempotent_replay,
            "attack": attack_payload(&result.attack)
        })),
        Err(error) => refused(error),
    }
}

async fn list_reports_handler(
    AuthUser(user): AuthUser,
    Query(page): Query<PageQuery>,
    Extension(database): Extension<Option<Database>>,
) -> Response {
    let Some(database) = database else {
        return unavailable();
    };
    let Some(universe_id) = user.universe_id else {
        return universe_required();
    };
    match database
        .missile_reports_for_user(
            &user.user_id,
            universe_id,
            page.before,
            page.limit.unwrap_or(DEFAULT_PAGE),
        )
        .await
    {
        Ok(reports) => success(reports.iter().map(report_payload).collect::<Vec<_>>()),
        Err(error) => failed(&error),
    }
}

async fn get_report_handler(
    AuthUser(user): AuthUser,
    Path(report_id): Path<String>,
    Extension(database): Extension<Option<Database>>,
) -> Response {
    let Some(database) = database else {
        return unavailable();
    };
    let Some(universe_id) = user.universe_id else {
        return universe_required();
    };
    match database
        .missile_report_for_user(&user.user_id, universe_id, &report_id)
        .await
    {
        Ok(Some(report)) => success(report_payload(&report)),
        Ok(None) => not_found("Report not found"),
        Err(error) => failed(&error),
    }
}

fn launch_input(user_id: String, universe_id: i64, request: MissileRequest) -> MissileLaunchInput {
    MissileLaunchInput {
        user_id,
        universe_id,
        command_id: request.command_id.trim().to_string(),
        origin_planet_id: request.origin_planet_id.trim().to_string(),
        target_galaxy: request.target_galaxy,
        target_system: request.target_system,
        target_position: request.target_position,
        missiles: request.missiles,
        primary_target: request.primary_target,
    }
}

fn place((galaxy, system, position): (i32, i32, i32)) -> serde_json::Value {
    serde_json::json!({"galaxy": galaxy, "system": system, "position": position})
}

fn attack_payload(attack: &MissileAttackRow) -> serde_json::Value {
    serde_json::json!({
        "attackId": attack.id,
        "commandId": attack.command_id,
        "status": attack.status,
        "origin": place(attack.origin),
        "target": place(attack.target),
        "missiles": attack.missiles,
        "primaryTarget": attack.primary_target,
        "launchedAt": attack.launched_at_unix,
        "arrivesAt": attack.arrives_at_unix
    })
}

fn report_payload(report: &MissileReportRow) -> serde_json::Value {
    let mut payload = serde_json::json!({
        "reportId": report.id,
        "role": report.role,
        "outcome": report.outcome,
        "opponent": report.opponent,
        "origin": place(report.origin),
        "target": place(report.target),
        "missiles": report.missiles,
        "intercepted": report.intercepted,
        "destroyed": report.destroyed,
        "resolvedAt": report.resolved_at_unix
    });
    if report.role == "attacker" {
        payload["primaryTarget"] = serde_json::json!(report.primary_target);
    }
    payload
}

fn refused(error: FleetWriteError) -> Response {
    match error {
        FleetWriteError::NotFound => not_found("Planet or target not found"),
        FleetWriteError::AccountTooNew(_) => super::fleet::fleet_error_response(error),
        FleetWriteError::IdempotencyConflict => conflict(&error.to_string()),
        FleetWriteError::UniverseMerging(ref merge) => {
            super::universe::merging_refusal(merge, &error.to_string())
        }
        FleetWriteError::UniverseNotOnline(access) => super::universe::not_playable(*access),
        FleetWriteError::Retryable(message) | FleetWriteError::Database(message) => {
            failed(&message)
        }
        other => bad_request(&other.to_string()),
    }
}

fn failed(error: &str) -> Response {
    tracing::error!(%error, "missile request failed");
    unavailable()
}

fn unavailable() -> Response {
    service_unavailable("Missiles are unavailable")
}

fn universe_required() -> Response {
    bad_request("Missiles require a universe-scoped session")
}
