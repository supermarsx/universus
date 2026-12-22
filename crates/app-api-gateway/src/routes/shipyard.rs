use axum::extract::{rejection::JsonRejection, Path};
use axum::response::Response;
use axum::routing::{get, post};
use axum::{Extension, Json, Router};
use game_economy::UnitClass;
use platform_db::{Database, GameplayCompletionKind, GameplayPlanetRow, GameplayResearchRow};
use serde::{Deserialize, Serialize};

use super::gameplay::{
    camel_case, map_order_error, map_write_error, parse_unit, unit_options, unit_quote,
    CancelledOrderPayload, CatalogError, GatewayGameplayError,
};
use crate::auth_guard::AuthUser;
use crate::authorization::{rule, ActorPolicy, RouteAuthorization};
use crate::response::{bad_request, conflict, not_found, service_unavailable, success};

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct BuildQueueItem {
    order_id: String,
    ship_type: String,
    count: i64,
    /// Units of this order that are already on the planet.
    delivered: i64,
    /// For a waiting order this includes the orders before it.
    completes_in_seconds: i64,
    /// `queued` for the order under construction, `waiting` for the others.
    status: String,
}

/// A ship, defence or missile. All of them are ordered by `shipType`.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct BuildOption {
    ship_type: String,
    class: UnitClass,
    #[serde(skip_serializing_if = "Option::is_none")]
    max_per_planet: Option<i64>,
    metal: i64,
    crystal: i64,
    deuterium: i64,
    build_time_seconds: i64,
}

#[derive(Debug, Deserialize)]
struct BuildPreviewRequest {
    #[serde(alias = "shipType", alias = "unitType")]
    ship_type: String,
    #[serde(alias = "quantity")]
    count: i64,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct BuildPreview {
    planet_id: String,
    ship_type: String,
    count: i64,
    total_metal: i64,
    total_crystal: i64,
    total_deuterium: i64,
    energy_required: i64,
    total_build_time_seconds: i64,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ShipyardBuildRequest {
    #[serde(alias = "planet_id")]
    planet_id: FlexiblePlanetId,
    #[serde(alias = "ship_type", alias = "unitType")]
    ship_type: String,
    #[serde(alias = "count")]
    quantity: i64,
}

#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum FlexiblePlanetId {
    String(String),
    Number(i64),
}

impl FlexiblePlanetId {
    fn into_planet_id(self) -> String {
        match self {
            Self::String(value) => value,
            Self::Number(value) => value.to_string(),
        }
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ShipyardBuildResponse {
    order_id: String,
    planet_id: String,
    ship_type: String,
    quantity: i64,
    completes_in_seconds: i64,
    queued: bool,
}

pub const POLICIES: &[RouteAuthorization] = &[
    rule!(
        "GET",
        "/api/shipyard/:planet_id/build-options",
        ActorPolicy::Player
    ),
    rule!(
        "POST",
        "/api/shipyard/:planet_id/build-preview",
        ActorPolicy::Player
    ),
    rule!("GET", "/api/shipyard/:planet_id/queue", ActorPolicy::Player),
    rule!(
        "POST",
        "/api/shipyard/:planet_id/queue/:order_id/cancel",
        ActorPolicy::Player
    ),
    rule!("POST", "/api/shipyard/build", ActorPolicy::Player),
];

pub fn router() -> Router {
    Router::new()
        .route("/api/shipyard/:planet_id/queue", get(queue_handler))
        .route(
            "/api/shipyard/:planet_id/queue/:order_id/cancel",
            post(cancel_handler),
        )
        .route(
            "/api/shipyard/:planet_id/build-options",
            get(build_options_handler),
        )
        .route(
            "/api/shipyard/:planet_id/build-preview",
            post(build_preview_handler),
        )
        .route("/api/shipyard/build", post(shipyard_build_handler))
}

async fn queue_handler(
    Path(planet_id): Path<String>,
    AuthUser(user): AuthUser,
    Extension(database): Extension<Option<Database>>,
) -> Response {
    let Some(database) = database else {
        return repository_unavailable();
    };
    match database
        .gameplay_planet_for_user(&user.user_id, &planet_id)
        .await
    {
        Ok(Some(_)) => {}
        Ok(None) => return not_found("Planet not found"),
        Err(_) => return repository_unavailable(),
    }
    match database
        .gameplay_shipyard_queue_for_user(&user.user_id)
        .await
    {
        Ok(queue) => success(
            queue
                .into_iter()
                .filter(|item| item.planet_id == planet_id)
                .map(|item| BuildQueueItem {
                    order_id: item.id,
                    ship_type: parse_unit(&item.item_type)
                        .map(|unit| camel_case(unit.key()))
                        .unwrap_or_else(|| "unknown".to_string()),
                    count: item.quantity.unwrap_or_default(),
                    delivered: item.delivered.unwrap_or_default(),
                    completes_in_seconds: item.finishes_in_seconds,
                    status: item.status,
                })
                .collect::<Vec<_>>(),
        ),
        Err(_) => repository_unavailable(),
    }
}

async fn build_options_handler(
    Path(planet_id): Path<String>,
    AuthUser(user): AuthUser,
    Extension(database): Extension<Option<Database>>,
) -> Response {
    let Some(database) = database else {
        return repository_unavailable();
    };
    let (planet, research, speed) = match load_state(&database, &user.user_id, &planet_id).await {
        Ok(state) => state,
        Err(response) => return response,
    };
    match unit_options(&planet, &research, speed) {
        Ok(options) => success(
            options
                .into_iter()
                .map(|option| BuildOption {
                    ship_type: camel_case(option.unit.key()),
                    class: option.unit.class(),
                    max_per_planet: option.unit.spec().max_per_location,
                    metal: option.cost.metal,
                    crystal: option.cost.crystal,
                    deuterium: option.cost.deuterium,
                    build_time_seconds: option.build_time_seconds,
                })
                .collect::<Vec<_>>(),
        ),
        Err(error) => catalog_error(error),
    }
}

async fn build_preview_handler(
    Path(planet_id): Path<String>,
    AuthUser(user): AuthUser,
    Extension(database): Extension<Option<Database>>,
    payload: Result<Json<BuildPreviewRequest>, JsonRejection>,
) -> Response {
    let Json(input) = match payload {
        Ok(value) => value,
        Err(_) => return bad_request("Invalid build preview payload"),
    };
    if input.count <= 0 {
        return bad_request("Count must be greater than zero");
    }
    let Some(unit) = parse_unit(&input.ship_type) else {
        return bad_request("Unit type not found");
    };
    let Some(database) = database else {
        return repository_unavailable();
    };
    let (planet, research, speed) = match load_state(&database, &user.user_id, &planet_id).await {
        Ok(state) => state,
        Err(response) => return response,
    };
    let max_quantity = match max_units_per_order(&database).await {
        Ok(max_quantity) => max_quantity,
        Err(response) => return response,
    };
    match unit_quote(
        &user.user_id,
        &planet,
        &research,
        unit,
        input.count,
        max_quantity,
        speed,
    ) {
        Ok(quote) => success(BuildPreview {
            planet_id,
            ship_type: quote.api_id,
            count: input.count,
            total_metal: quote.input.metal_cost,
            total_crystal: quote.input.crystal_cost,
            total_deuterium: quote.input.deuterium_cost,
            energy_required: quote.input.energy_required,
            total_build_time_seconds: quote.input.duration_seconds,
        }),
        Err(error) => catalog_error(error),
    }
}

async fn shipyard_build_handler(
    AuthUser(user): AuthUser,
    Extension(database): Extension<Option<Database>>,
    payload: Result<Json<ShipyardBuildRequest>, JsonRejection>,
) -> Response {
    let Json(input) = match payload {
        Ok(value) => value,
        Err(_) => return bad_request("Invalid shipyard build payload"),
    };
    let planet_id = input.planet_id.into_planet_id();
    if planet_id.trim().is_empty() {
        return bad_request("Planet id is required");
    }
    if input.quantity <= 0 {
        return bad_request("Quantity must be greater than zero");
    }
    if input.ship_type.trim().is_empty() {
        return bad_request("Ship type is required");
    }
    let Some(unit) = parse_unit(&input.ship_type) else {
        return bad_request("Unit type not found");
    };
    let Some(database) = database else {
        return repository_unavailable();
    };
    let (planet, research, speed) = match load_state(&database, &user.user_id, &planet_id).await {
        Ok(state) => state,
        Err(response) => return response,
    };
    let max_quantity = match max_units_per_order(&database).await {
        Ok(max_quantity) => max_quantity,
        Err(response) => return response,
    };
    let quote = match unit_quote(
        &user.user_id,
        &planet,
        &research,
        unit,
        input.quantity,
        max_quantity,
        speed,
    ) {
        Ok(quote) => quote,
        Err(error) => return catalog_error(error),
    };
    match database.gameplay_enqueue_ships(&quote.input).await {
        Ok(item) => success(ShipyardBuildResponse {
            order_id: item.id,
            planet_id: item.planet_id,
            ship_type: quote.api_id,
            quantity: item.quantity.unwrap_or_default(),
            completes_in_seconds: item.finishes_in_seconds,
            queued: true,
        }),
        Err(error) => gameplay_error(
            map_order_error(error, &planet, &quote.input),
            "Planet not found",
        ),
    }
}

async fn cancel_handler(
    Path((planet_id, order_id)): Path<(String, String)>,
    AuthUser(user): AuthUser,
    Extension(database): Extension<Option<Database>>,
) -> Response {
    let Some(database) = database else {
        return repository_unavailable();
    };
    match database
        .gameplay_cancel_order(
            GameplayCompletionKind::Shipyard,
            &user.user_id,
            Some(&planet_id),
            &order_id,
        )
        .await
    {
        Ok(order) => success(CancelledOrderPayload::from(order)),
        Err(error) => gameplay_error(map_write_error(error), "Order not found"),
    }
}

async fn max_units_per_order(database: &Database) -> Result<i64, Response> {
    database
        .gameplay_order_limits()
        .await
        .map(|limits| limits.max_units_per_order)
        .map_err(|_| repository_unavailable())
}

async fn load_state(
    database: &Database,
    user_id: &str,
    planet_id: &str,
) -> Result<(GameplayPlanetRow, GameplayResearchRow, i32), Response> {
    let planet = database
        .gameplay_planet_for_user(user_id, planet_id)
        .await
        .map_err(|_| repository_unavailable())?
        .ok_or_else(|| not_found("Planet not found"))?;
    let research = database
        .gameplay_research_for_user(user_id)
        .await
        .map_err(|_| repository_unavailable())?
        .ok_or_else(|| service_unavailable("Gameplay state is unavailable"))?;
    let speed = database
        .gameplay_universe_speed(planet.universe_id)
        .await
        .map_err(|_| repository_unavailable())?
        .ok_or_else(repository_unavailable)?;
    Ok((planet, research, speed))
}

fn catalog_error(error: CatalogError) -> Response {
    bad_request(&error.to_string())
}

fn gameplay_error(error: GatewayGameplayError, not_found_message: &str) -> Response {
    match error {
        GatewayGameplayError::BadRequest(message) => bad_request(&message),
        GatewayGameplayError::NotFound => not_found(not_found_message),
        GatewayGameplayError::Conflict(message) => conflict(&message),
        GatewayGameplayError::Unavailable => repository_unavailable(),
    }
}

fn repository_unavailable() -> Response {
    service_unavailable("Gameplay repository is unavailable")
}
