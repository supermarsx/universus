use axum::extract::{
    rejection::{JsonRejection, QueryRejection},
    Path, Query,
};
use axum::response::Response;
use axum::routing::{get, post};
use axum::{Extension, Json, Router};
use game_economy::{Unit, UnitClass};
use platform_db::{
    Database, GameplayCompletionKind, GameplayOrderContext, GameplayQueueRow, OrderPlace,
    UnitModifiers, UnitValues,
};
use serde::{Deserialize, Serialize};

use super::gameplay::{
    camel_case, catalog_error, map_order_error, map_write_error, new_order, parse_unit, stored,
    unit_options, unit_quote, CancelledOrderPayload, GatewayGameplayError,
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
    #[serde(skip_serializing_if = "Option::is_none")]
    next_unit_in_seconds: Option<i64>,
    /// `queued` for the order under construction, `waiting` for the others.
    status: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct RapidFire {
    ship_type: String,
    value: u32,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct UnitStats {
    #[serde(flatten)]
    values: UnitValues,
    rapid_fire: Vec<RapidFire>,
}

impl UnitStats {
    fn new(unit: Unit, modifiers: &UnitModifiers) -> Result<Self, String> {
        Ok(Self {
            values: modifiers.values(unit)?,
            rapid_fire: modifiers
                .rapid_fire(unit)
                .iter()
                .map(|&(target, value)| RapidFire {
                    ship_type: camel_case(target.key()),
                    value,
                })
                .collect(),
        })
    }
}

/// A ship, defence or missile. All of them are ordered by `shipType`.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct BuildOption {
    #[serde(flatten)]
    limits: super::gameplay::UnitLimits,
    ship_type: String,
    class: UnitClass,
    #[serde(skip_serializing_if = "Option::is_none")]
    max_per_planet: Option<i64>,
    metal: i64,
    crystal: i64,
    deuterium: i64,
    /// Missing for a locked unit: what it still needs will change the time.
    #[serde(skip_serializing_if = "Option::is_none")]
    build_time_seconds: Option<i64>,
    /// False if a prerequisite is missing. The tech tree tells which.
    available: bool,
    stats: UnitStats,
    base_stats: UnitStats,
    #[serde(skip_serializing_if = "Option::is_none")]
    crawler_progression: Option<Vec<platform_db::CrawlerStep>>,
}

impl BuildOption {
    fn new(
        unit: Unit,
        build_time_seconds: Option<i64>,
        modifiers: &UnitModifiers,
        context: &GameplayOrderContext,
    ) -> Result<Self, String> {
        let spec = unit.spec();
        Ok(Self {
            crawler_progression: None,
            stats: UnitStats::new(unit, modifiers)?,
            limits: super::gameplay::UnitLimits::new(context, build_time_seconds),
            base_stats: UnitStats::new(unit, &UnitModifiers::base())?,
            ship_type: camel_case(unit.key()),
            class: unit.class(),
            max_per_planet: spec.max_per_location,
            metal: spec.cost.metal,
            crystal: spec.cost.crystal,
            deuterium: spec.cost.deuterium,
            build_time_seconds,
            available: build_time_seconds.is_some(),
        })
    }
}

#[derive(Debug, Deserialize)]
struct BuildOptionsQuery {
    /// Also list units with missing prerequisites, after the others.
    #[serde(default)]
    locked: bool,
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
    ship_type: Option<String>,
    #[serde(alias = "count")]
    quantity: Option<i64>,
    items: Option<Vec<BatchItem>>,
    /// The same order sent again with the same key is carried out once.
    #[serde(default)]
    command_id: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct BatchItem {
    ship_type: String,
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
                    next_unit_in_seconds: item.next_unit_in_seconds,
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
    query: Result<Query<BuildOptionsQuery>, QueryRejection>,
) -> Response {
    let Ok(Query(query)) = query else {
        return bad_request("locked must be true or false");
    };
    let Some(database) = database else {
        return repository_unavailable();
    };
    let site = match database
        .gameplay_building_context(&user.user_id, &planet_id)
        .await
    {
        Ok(Some(site)) => site,
        Ok(None) => return not_found("Planet not found"),
        Err(_) => return repository_unavailable(),
    };
    let context = &site.orders;
    let open = match unit_options(context) {
        Ok(options) => options,
        Err(error) => return catalog_error(error),
    };
    let Ok(modifiers) = database.shipyard_modifiers(context).await else {
        return repository_unavailable();
    };
    let locked = Unit::ALL
        .iter()
        .filter(|unit| query.locked && open.iter().all(|option| option.unit != **unit))
        .map(|unit| BuildOption::new(*unit, None, &modifiers, context));
    match open
        .iter()
        .map(|option| {
            BuildOption::new(
                option.unit,
                Some(option.build_time_seconds),
                &modifiers,
                context,
            )
        })
        .chain(locked)
        .collect::<Result<Vec<_>, _>>()
    {
        Ok(mut options) => {
            if let Some(crawler) = options
                .iter_mut()
                .find(|o| o.ship_type == camel_case(Unit::Excavator.key()))
            {
                let Ok(steps) = site.crawler_progression() else {
                    return repository_unavailable();
                };
                crawler.crawler_progression = Some(steps);
            }
            success(options)
        }
        Err(_) => repository_unavailable(),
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
    let context = match load_state(&database, &user.user_id, &planet_id).await {
        Ok(state) => state,
        Err(response) => return response,
    };
    match unit_quote(&user.user_id, &context, unit, input.count) {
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
    if let Some(items) = input.items {
        if input.ship_type.is_some() || input.quantity.is_some() {
            return bad_request("Provide either one order or a batch");
        }
        let Some(key) = input.command_id else {
            return bad_request("A commandId is required for a batch");
        };
        let Some(database) = database else {
            return repository_unavailable();
        };
        return build_batch(&database, &user.user_id, &planet_id, &key, items).await;
    }
    let (Some(ship_type), Some(count)) = (input.ship_type, input.quantity) else {
        return bad_request("Invalid shipyard build payload");
    };
    if count <= 0 {
        return bad_request("Quantity must be greater than zero");
    }
    if ship_type.trim().is_empty() {
        return bad_request("Ship type is required");
    }
    let Some(unit) = parse_unit(&ship_type) else {
        return bad_request("Unit type not found");
    };
    let Some(database) = database else {
        return repository_unavailable();
    };
    let quantity = count.to_string();
    let command = match new_order(
        &database,
        &user.user_id,
        input.command_id.as_deref(),
        &["units", &planet_id, unit.key(), &quantity],
    )
    .await
    {
        Ok(command) => command,
        Err(response) => return response,
    };
    let context = match load_state(&database, &user.user_id, &planet_id).await {
        Ok(state) => state,
        Err(response) => return response,
    };
    let quote = match unit_quote(&user.user_id, &context, unit, count) {
        Ok(quote) => quote,
        Err(error) => return catalog_error(error),
    };
    // Given to every request with this key.
    let answer = |item: GameplayQueueRow| {
        stored(ShipyardBuildResponse {
            order_id: item.id,
            planet_id: item.planet_id,
            ship_type: quote.api_id.clone(),
            quantity: item.quantity.unwrap_or_default(),
            completes_in_seconds: item.finishes_in_seconds,
            queued: true,
        })
    };
    match database
        .order_once(OrderPlace::Units, &quote.input, command.as_ref(), &answer)
        .await
    {
        Ok(order) => success(order),
        Err(error) => gameplay_error(
            map_order_error(error, &context.planet, &quote.input),
            "Planet not found",
        ),
    }
}

/// Fingerprint canonical types in the chosen order. A successful retry must
/// return the original completion times even if the shipyard has since changed.
async fn build_batch(
    database: &Database,
    user_id: &str,
    planet_id: &str,
    key: &str,
    items: Vec<BatchItem>,
) -> Response {
    if !(1..=32).contains(&items.len()) {
        return bad_request("A shipyard batch requires 1 to 32 items");
    }
    let mut requested = Vec::with_capacity(items.len());
    let mut distinct = std::collections::BTreeSet::new();
    for item in items {
        let Some(unit) = parse_unit(&item.ship_type) else {
            return bad_request("Unit type not found");
        };
        if item.quantity <= 0 || unit.class() == UnitClass::Missile || !distinct.insert(unit) {
            return bad_request("Provide a positive quantity once per ship or defence type");
        }
        requested.push((unit, item.quantity));
    }
    let lines: Vec<_> = requested
        .iter()
        .map(|(unit, count)| format!("{}:{count}", unit.key()))
        .collect();
    let mut fingerprint = vec!["units_batch", planet_id];
    fingerprint.extend(lines.iter().map(String::as_str));
    let command = match new_order(database, user_id, Some(key), &fingerprint).await {
        Ok(Some(command)) => command,
        Ok(None) => return bad_request("A commandId is required for a batch"),
        Err(response) => return response,
    };
    let answer = |rows: Vec<GameplayQueueRow>| {
        let orders: Vec<_> = rows
            .into_iter()
            .map(|item| ShipyardBuildResponse {
                order_id: item.id,
                planet_id: item.planet_id,
                ship_type: camel_case(&item.item_type),
                quantity: item.quantity.unwrap_or_default(),
                completes_in_seconds: item.finishes_in_seconds,
                queued: true,
            })
            .collect();
        serde_json::json!({"orders": orders})
    };
    match database
        .order_units_once(planet_id, &requested, &command, &answer)
        .await
    {
        Ok(data) => success(data),
        Err(error) => gameplay_error(map_write_error(error), "Planet not found"),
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

async fn load_state(
    database: &Database,
    user_id: &str,
    planet_id: &str,
) -> Result<GameplayOrderContext, Response> {
    database
        .gameplay_order_context(user_id, planet_id)
        .await
        .map_err(|_| repository_unavailable())?
        .ok_or_else(|| not_found("Planet not found"))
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
