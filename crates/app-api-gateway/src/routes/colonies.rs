//! Giving up a colony (PLN-009).
//!
//! `GET` names what will be lost and what stands against it. `POST` does it, and
//! wants the password.

use std::collections::BTreeMap;

use axum::extract::rejection::JsonRejection;
use axum::extract::Path;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Extension, Json, Router};
use platform_db::{
    AbandonBlocker, AbandonError, AbandonPreview, Database, GameplayWriteError, OrderCommand,
};
use serde::{Deserialize, Serialize};

use super::auth::{confirm_password, session_security};
use super::gameplay::{camel_case, stored};
use crate::accounts::AccountRepository;
use crate::auth_guard::AuthUser;
use crate::authorization::{rule, ActorPolicy, RouteAuthorization};
use crate::response::{
    bad_request, conflict, not_found, service_unavailable, success, unauthorized, Rejection,
};

pub(super) const POLICIES: &[RouteAuthorization] = &[
    rule!(
        "GET",
        "/api/planets/:planet_id/relocate",
        ActorPolicy::Player
    ),
    rule!(
        "POST",
        "/api/planets/:planet_id/relocate",
        ActorPolicy::Player
    ),
    rule!(
        "GET",
        "/api/planets/:planet_id/abandon",
        ActorPolicy::Player
    ),
    rule!(
        "POST",
        "/api/planets/:planet_id/abandon",
        ActorPolicy::Player
    ),
];

pub(super) fn router() -> Router {
    Router::new()
        .route(
            "/api/planets/:planet_id/relocate",
            get(relocation_preview)
                .post(relocate)
                .route_layer(axum::middleware::from_fn(super::shop::purchase_session)),
        )
        .route("/api/planets/:planet_id/abandon", get(preview_handler))
        .route("/api/planets/:planet_id/abandon", post(abandon_handler))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AbandonRequest {
    password: String,
    /// The same request sent again with the same key gets the same answer.
    #[serde(default)]
    command_id: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ColonyPayload {
    planet_id: i32,
    name: String,
    galaxy: i32,
    system: i32,
    position: i32,
    /// The moon that goes with the planet.
    moon_name: Option<String>,
    losses: LossesPayload,
    can_abandon: bool,
    blockers: Vec<BlockerPayload>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct LossesPayload {
    metal: i64,
    crystal: i64,
    deuterium: i64,
    ships: BTreeMap<String, i64>,
    defences: BTreeMap<String, i64>,
    missiles: BTreeMap<String, i64>,
    buildings: BTreeMap<String, i32>,
    moon_buildings: BTreeMap<String, i32>,
    /// Orders under way. What was paid for them is not returned.
    open_orders: i64,
    points: i64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct BlockerPayload {
    kind: &'static str,
    message: &'static str,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    fleets: Vec<FleetPayload>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct FleetPayload {
    fleet_id: String,
    mission: String,
    status: String,
    galaxy: i32,
    system: i32,
    position: i32,
}

async fn relocation_preview(
    AuthUser(user): AuthUser,
    Extension(db): Extension<Option<Database>>,
    Path(planet): Path<i32>,
) -> Response {
    relocation_response(db, &user.user_id, planet, None).await
}

async fn relocate(
    AuthUser(user): AuthUser,
    Extension(db): Extension<Option<Database>>,
    Path(planet): Path<i32>,
    payload: Result<Json<platform_db::PlanetRelocation>, JsonRejection>,
) -> Response {
    let Ok(Json(input)) = payload else {
        return bad_request("Invalid relocation payload");
    };
    relocation_response(db, &user.user_id, planet, Some(&input)).await
}

async fn relocation_response(
    db: Option<Database>,
    user: &str,
    planet: i32,
    input: Option<&platform_db::PlanetRelocation>,
) -> Response {
    use platform_db::PremiumShopError as Error;
    let Some(db) = db else {
        return repository_unavailable();
    };
    let Ok(id) = user.parse() else {
        return unauthorized("Invalid player");
    };
    match db.planet_relocation(id, planet, input).await {
        Ok(status) => success(status),
        Err(Error::Conflict(code)) => (
            StatusCode::CONFLICT,
            Json(serde_json::json!({"success":false,"code":code,"error":code})),
        )
            .into_response(),
        Err(Error::Invalid(_)) => bad_request("Invalid relocation payload"),
        Err(Error::NotFound(_)) => not_found("Planet not found"),
        Err(_) => repository_unavailable(),
    }
}

async fn preview_handler(
    AuthUser(user): AuthUser,
    Extension(database): Extension<Option<Database>>,
    Path(planet_id): Path<i32>,
) -> Response {
    let Some(database) = database else {
        return repository_unavailable();
    };
    match database
        .preview_abandon_colony(&user.user_id, &planet_id.to_string())
        .await
    {
        Ok(colony) => success(colony_payload(colony)),
        Err(error) => abandon_error(error),
    }
}

async fn abandon_handler(
    AuthUser(user): AuthUser,
    Extension(database): Extension<Option<Database>>,
    Extension(accounts): Extension<AccountRepository>,
    Path(planet_id): Path<i32>,
    payload: Result<Json<AbandonRequest>, JsonRejection>,
) -> Response {
    let Ok(Json(input)) = payload else {
        return bad_request("The password is required");
    };
    let Some(database) = database else {
        return repository_unavailable();
    };
    let confirmed: Result<(), Rejection> = async {
        let security = session_security()?;
        confirm_password(&accounts, &security, &user.user_id, &input.password).await?;
        Ok(())
    }
    .await;
    if let Err(refused) = confirmed {
        return refused.into_response();
    }
    let planet_id = planet_id.to_string();
    let command = match OrderCommand::new(
        &user.user_id,
        input.command_id.as_deref(),
        &["abandon", &planet_id],
    ) {
        Ok(command) => command,
        Err(GameplayWriteError::Invalid(message)) => return bad_request(&message),
        Err(_) => return repository_unavailable(),
    };
    let answer = |colony| stored(colony_payload(colony));
    match database
        .abandon_colony_once(&user.user_id, &planet_id, command.as_ref(), &answer)
        .await
    {
        Ok(colony) => success(colony),
        Err(error) => abandon_error(error),
    }
}

fn colony_payload(colony: AbandonPreview) -> ColonyPayload {
    let (galaxy, system, position) = colony.coordinates;
    let losses = colony.losses;
    ColonyPayload {
        planet_id: colony.planet_id,
        name: colony.name,
        galaxy,
        system,
        position,
        moon_name: colony.moon_name,
        losses: LossesPayload {
            metal: losses.metal,
            crystal: losses.crystal,
            deuterium: losses.deuterium,
            ships: client_keys(losses.ships),
            defences: client_keys(losses.defences),
            missiles: client_keys(losses.missiles),
            buildings: client_keys(losses.buildings),
            moon_buildings: client_keys(losses.moon_buildings),
            open_orders: losses.open_orders,
            points: losses.points,
        },
        can_abandon: colony.blockers.is_empty(),
        blockers: colony.blockers.into_iter().map(blocker_payload).collect(),
    }
}

fn client_keys<V>(values: BTreeMap<String, V>) -> BTreeMap<String, V> {
    values
        .into_iter()
        .map(|(key, value)| (camel_case(&key), value))
        .collect()
}

fn blocker_payload(blocker: AbandonBlocker) -> BlockerPayload {
    let (kind, message) = match &blocker {
        AbandonBlocker::HomePlanet => ("home_planet", "Your first planet cannot be given up"),
        AbandonBlocker::FleetsInFlight(_) => (
            "fleets_in_flight",
            "Your fleets are on their way to or from this planet or its moon",
        ),
        AbandonBlocker::OpenTrade => ("open_trade", "A trade uses this planet"),
        AbandonBlocker::ResearchRunning => (
            "research_running",
            "Your research uses the laboratory of this planet",
        ),
        AbandonBlocker::UniverseInMaintenance => {
            ("universe_in_maintenance", "The universe is in maintenance")
        }
    };
    let fleets = match blocker {
        AbandonBlocker::FleetsInFlight(fleets) => fleets
            .into_iter()
            .map(|fleet| FleetPayload {
                fleet_id: fleet.fleet_id,
                mission: fleet.mission,
                status: fleet.status,
                galaxy: fleet.target.0,
                system: fleet.target.1,
                position: fleet.target.2,
            })
            .collect(),
        _ => Vec::new(),
    };
    BlockerPayload {
        kind,
        message,
        fleets,
    }
}

fn abandon_error(error: AbandonError) -> Response {
    match error {
        AbandonError::NotFound => not_found("Planet not found"),
        AbandonError::Restricted => unauthorized("This account cannot play now"),
        AbandonError::Vacation => conflict("Vacation mode is on"),
        AbandonError::BadKey(message) => conflict(&message),
        AbandonError::Blocked(blockers) => {
            let blockers = blockers
                .into_iter()
                .map(blocker_payload)
                .collect::<Vec<_>>();
            let reasons = blockers
                .iter()
                .map(|blocker| blocker.message)
                .collect::<Vec<_>>()
                .join(". ");
            (
                StatusCode::CONFLICT,
                Json(serde_json::json!({
                    "success": false,
                    "code": "planet_not_abandonable",
                    "error": format!("The planet cannot be given up. {reasons}"),
                    "blockers": blockers
                })),
            )
                .into_response()
        }
        AbandonError::Retryable(error) | AbandonError::Database(error) => {
            tracing::error!(%error, "a colony could not be given up");
            repository_unavailable()
        }
    }
}

fn repository_unavailable() -> Response {
    service_unavailable("Gameplay repository is unavailable")
}
