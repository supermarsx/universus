//! Moons of the player: buildings, units, phalanx and jump gate.
//!
//! A moon of someone else is not found. What everyone may see is what the map
//! shows. A moon is attacked with the fleet mission "destroy" only.

use std::collections::{BTreeMap, HashMap};

use axum::extract::rejection::{JsonRejection, QueryRejection};
use axum::extract::{Path, Query};
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Extension, Json, Router};
use game_economy::{Building, Requirement, UnitClass};
use platform_db::{
    buildable_on_moon, moon_buildings, rules_display_name, Database, GameplayCompletionKind,
    HomeDebris, MoonActionError, MoonBuildingRefusal, MoonOrderContext, MoonRow, OrderPlace,
    PHALANX_TIME_ERROR_SECONDS,
};
use serde::{Deserialize, Serialize};

use super::gameplay::{
    building_quote, camel_case, catalog_error, map_order_error, map_write_error, new_order,
    parse_unit, stored, unit_options, unit_quote, CancelledOrderPayload, CanonicalQuote,
    CatalogError, GatewayGameplayError,
};
use super::planet_images::{moon_development, OwnPictures, Pictures, PublicPictures, Subject};
use super::planets::DebrisPayload;
use crate::accounts::AccountRepository;
use crate::auth_guard::AuthUser;
use crate::authorization::{rule, ActorPolicy, RouteAuthorization};
use crate::response::{bad_request, conflict, not_found, service_unavailable, success};

const NO_MOON: &str = "Moon not found";
const RESOURCES_STAY: &str = "Only ships jump. Resources stay on the moon they leave";

type Coordinates = (i32, i32, i32);

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct MoonPayload {
    id: i32,
    #[serde(flatten)]
    pictures: OwnPictures,
    planet_id: i32,
    name: String,
    galaxy: i32,
    system: i32,
    position: i32,
    diameter: i32,
    fields_used: i32,
    fields_max: i32,
    metal: i64,
    crystal: i64,
    deuterium: i64,
    buildings: BTreeMap<String, i32>,
    ships: BTreeMap<String, i64>,
    defences: BTreeMap<String, i64>,
    /// Around the moon and its planet. `null` without any.
    debris: Option<DebrisPayload>,
    has_jump_gate: bool,
    /// Missing without the building.
    #[serde(skip_serializing_if = "Option::is_none")]
    phalanx_ready_in_seconds: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    jump_gate_ready_in_seconds: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    jump_gate_notice: Option<&'static str>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct PublicMoonPayload {
    id: i32,
    #[serde(flatten)]
    pictures: Option<PublicPictures>,
    name: String,
    owner: String,
    galaxy: i32,
    system: i32,
    position: i32,
    diameter: i32,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct BuildRequest {
    #[serde(alias = "building_type")]
    building_type: String,
    /// The same order sent again with the same key is carried out once.
    #[serde(default)]
    command_id: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct UnitRequest {
    #[serde(alias = "ship_type", alias = "unitType")]
    ship_type: String,
    #[serde(alias = "count")]
    quantity: i64,
    #[serde(default)]
    command_id: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct MoonBuildingPayload {
    levels: Vec<platform_db::BuildingLevel>,
    demolition_enabled: bool,
    demolition_busy: bool,
    upgrade_busy: bool,
    queue_limit: i32,
    queue_bonus: i32,
    demolition_seconds: i64,
    building_type: String,
    name: String,
    current_level: i32,
    next_level: i32,
    available: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    quote: Option<PricePayload>,
    #[serde(skip_serializing_if = "Option::is_none")]
    unavailable_reason: Option<String>,
    /// The reason for programs: see [`BuildingRefusal::code`].
    #[serde(skip_serializing_if = "Option::is_none")]
    refusal_code: Option<&'static str>,
    #[serde(flatten)]
    refusal_facts: Option<RefusalFacts>,
}

/// What a text about the refusal needs beside its code.
#[derive(Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
struct RefusalFacts {
    /// The highest level, or the number of fields.
    #[serde(skip_serializing_if = "Option::is_none")]
    limit: Option<i32>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    missing_requirements: Vec<MissingRequirementPayload>,
}

/// As a requirement in the tech tree.
#[derive(Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
struct MissingRequirementPayload {
    id: String,
    level: i32,
    current_level: i32,
}

/// Why a building has no price.
#[derive(Debug)]
enum BuildingRefusal {
    Moon(MoonBuildingRefusal),
    Rules(CatalogError),
}

impl BuildingRefusal {
    fn reason(&self) -> String {
        match self {
            Self::Moon(refusal) => refusal.to_string(),
            Self::Rules(error) => error.to_string(),
        }
    }

    /// `missing_requirements`, a code of [`MoonBuildingRefusal`] or `unavailable`.
    fn code(&self) -> &'static str {
        match self {
            Self::Moon(refusal) => refusal.code(),
            Self::Rules(CatalogError::MissingPrerequisites(_)) => "missing_requirements",
            Self::Rules(_) => "unavailable",
        }
    }

    fn facts(&self) -> RefusalFacts {
        let (limit, missing) = match self {
            Self::Moon(MoonBuildingRefusal::LunarBaseComplete { max }) => (Some(*max), &[][..]),
            Self::Moon(MoonBuildingRefusal::NoFreeField { total }) => (Some(*total), &[][..]),
            Self::Rules(CatalogError::MissingPrerequisites(missing)) => (None, &missing[..]),
            _ => (None, &[][..]),
        };
        RefusalFacts {
            limit,
            missing_requirements: missing
                .iter()
                .map(|(requirement, current_level)| {
                    let (key, level) = match requirement {
                        Requirement::Building(building, level) => (building.key(), *level),
                        Requirement::Technology(technology, level) => (technology.key(), *level),
                    };
                    MissingRequirementPayload {
                        id: camel_case(key),
                        level,
                        current_level: *current_level,
                    }
                })
                .collect(),
        }
    }

    /// The same answer as before, with the code and its facts beside the text.
    fn response(self) -> Response {
        let status = match self {
            Self::Moon(_) | Self::Rules(CatalogError::NotNow(_)) => StatusCode::CONFLICT,
            Self::Rules(_) => StatusCode::BAD_REQUEST,
        };
        (
            status,
            Json(BuildingRefusalAnswer {
                success: false,
                error: self.reason(),
                code: self.code(),
                facts: self.facts(),
            }),
        )
            .into_response()
    }
}

#[derive(Debug, Serialize)]
struct BuildingRefusalAnswer {
    success: bool,
    error: String,
    code: &'static str,
    #[serde(flatten)]
    facts: RefusalFacts,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct PricePayload {
    metal: i64,
    crystal: i64,
    deuterium: i64,
    time_seconds: i64,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct MoonUnitPayload {
    #[serde(flatten)]
    limits: super::gameplay::UnitLimits,
    ship_type: String,
    class: UnitClass,
    #[serde(skip_serializing_if = "Option::is_none")]
    max_per_moon: Option<i64>,
    metal: i64,
    crystal: i64,
    deuterium: i64,
    build_time_seconds: i64,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct MoonOrderPayload {
    #[serde(skip_serializing_if = "Option::is_none")]
    resource_estimate: Option<platform_db::QueueResourceEstimate>,
    order_id: String,
    moon_id: i32,
    /// The building or unit.
    item_type: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    level_target: Option<i32>,
    is_demolition: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    quantity: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    delivered: Option<i64>,
    /// For a waiting order this includes the orders before it.
    finishes_in_seconds: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    next_unit_in_seconds: Option<i64>,
    status: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ScanRequest {
    target_galaxy: i32,
    target_system: i32,
    target_position: i32,
}

#[derive(Debug, Serialize)]
struct Place {
    galaxy: i32,
    system: i32,
    position: i32,
}

impl From<Coordinates> for Place {
    fn from((galaxy, system, position): Coordinates) -> Self {
        Self {
            galaxy,
            system,
            position,
        }
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ScanPayload {
    target: Place,
    movements: Vec<MovementPayload>,
    /// Every shown time can be off by this much.
    time_error_seconds: i64,
    deuterium_cost: i64,
    deuterium_left: i64,
    next_scan_in_seconds: i64,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct MovementPayload {
    mission: String,
    returning: bool,
    origin: Place,
    destination: Place,
    /// Unix seconds. Missing on the way back.
    #[serde(skip_serializing_if = "Option::is_none")]
    arrives_at: Option<i64>,
    /// Missing if the fleet stays at its destination.
    #[serde(skip_serializing_if = "Option::is_none")]
    returns_at: Option<i64>,
    speed: i64,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ScanRecordPayload {
    target: Place,
    movements: i32,
    deuterium_cost: i64,
    scanned_at: i64,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct JumpRequest {
    to_moon_id: i32,
    ships: BTreeMap<String, i64>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct JumpPayload {
    from_moon_id: i32,
    to_moon_id: i32,
    ships: BTreeMap<String, i64>,
    cooldown_seconds: i64,
    notice: &'static str,
}

#[derive(Debug, Deserialize)]
struct DestroyChanceQuery {
    galaxy: i32,
    system: i32,
    position: i32,
    deathstars: i64,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct DestroyChancePayload {
    diameter: i32,
    deathstars: i64,
    destroy_chance_percent: f64,
    /// For each deathstar, if the moon survives the attempt.
    deathstar_loss_percent: f64,
    notice: &'static str,
}

pub const POLICIES: &[RouteAuthorization] = &[
    rule!("GET", "/api/moons", ActorPolicy::Player),
    rule!("GET", "/api/moons/:planet_id", ActorPolicy::Player),
    rule!("GET", "/api/moons/id/:moon_id", ActorPolicy::Player),
    rule!("GET", "/api/moons/public/:moon_id", ActorPolicy::Player),
    rule!("GET", "/api/moons/destroy-chance", ActorPolicy::Player),
    rule!("GET", "/api/moons/:moon_id/buildings", ActorPolicy::Player),
    rule!("POST", "/api/moons/:moon_id/demolish", ActorPolicy::Player),
    rule!("POST", "/api/moons/:moon_id/build", ActorPolicy::Player),
    rule!(
        "GET",
        "/api/moons/:moon_id/build-queue",
        ActorPolicy::Player
    ),
    rule!(
        "POST",
        "/api/moons/:moon_id/build-queue/:order_id/cancel",
        ActorPolicy::Player
    ),
    rule!("GET", "/api/moons/:moon_id/units", ActorPolicy::Player),
    rule!("POST", "/api/moons/:moon_id/units", ActorPolicy::Player),
    rule!("GET", "/api/moons/:moon_id/unit-queue", ActorPolicy::Player),
    rule!(
        "POST",
        "/api/moons/:moon_id/unit-queue/:order_id/cancel",
        ActorPolicy::Player
    ),
    rule!("POST", "/api/moons/:moon_id/phalanx", ActorPolicy::Player),
    rule!(
        "GET",
        "/api/moons/:moon_id/phalanx/scans",
        ActorPolicy::Player
    ),
    rule!("POST", "/api/moons/:moon_id/jump-gate", ActorPolicy::Player),
];

pub fn router() -> Router {
    Router::new()
        .route("/api/moons", get(list_moons))
        .route("/api/moons/id/:moon_id", get(own_moon))
        .route("/api/moons/public/:moon_id", get(public_moon))
        .route("/api/moons/destroy-chance", get(destroy_chance))
        .route("/api/moons/:planet_id", get(moon_of_planet))
        .route("/api/moons/:moon_id/buildings", get(buildings))
        .route(
            "/api/moons/:moon_id/demolish",
            post(super::gameplay::demolish::<true>),
        )
        .route("/api/moons/:moon_id/build", post(build))
        .route("/api/moons/:moon_id/build-queue", get(build_queue))
        .route(
            "/api/moons/:moon_id/build-queue/:order_id/cancel",
            post(cancel_building),
        )
        .route("/api/moons/:moon_id/units", get(units))
        .route("/api/moons/:moon_id/units", post(order_units))
        .route("/api/moons/:moon_id/unit-queue", get(unit_queue))
        .route(
            "/api/moons/:moon_id/unit-queue/:order_id/cancel",
            post(cancel_units),
        )
        .route("/api/moons/:moon_id/phalanx", post(scan))
        .route("/api/moons/:moon_id/phalanx/scans", get(scan_log))
        .route("/api/moons/:moon_id/jump-gate", post(jump))
}

async fn list_moons(
    AuthUser(user): AuthUser,
    Extension(accounts): Extension<AccountRepository>,
    Extension(database): Extension<Option<Database>>,
) -> Response {
    let Some(database) = database else {
        return unavailable();
    };
    match database.moons_for_user(&user.user_id).await {
        Ok(moons) => {
            answer_moons(&accounts, database, &user.user_id, moons, |moons| {
                success(moons)
            })
            .await
        }
        Err(_) => unavailable(),
    }
}

/// With the debris around them, which is that of their planets.
async fn answer_moons(
    accounts: &AccountRepository,
    database: Database,
    user_id: &str,
    moons: Vec<MoonRow>,
    answer: impl FnOnce(Vec<MoonPayload>) -> Response,
) -> Response {
    let Ok(debris) = database.debris_at_planets_of(user_id).await else {
        return unavailable();
    };
    let pictures = Pictures::new(accounts, &Some(database));
    answer(moon_payloads(&pictures, moons, &debris).await)
}

async fn own_moon(
    Path(moon_id): Path<String>,
    AuthUser(user): AuthUser,
    Extension(accounts): Extension<AccountRepository>,
    Extension(database): Extension<Option<Database>>,
) -> Response {
    let Some(database) = database else {
        return unavailable();
    };
    match load_moon(&database, &user.user_id, &moon_id).await {
        Ok(moon) => {
            answer_moons(
                &accounts,
                database,
                &user.user_id,
                vec![moon],
                |mut moons| success(moons.pop()),
            )
            .await
        }
        Err(response) => response,
    }
}

async fn moon_of_planet(
    Path(planet_id): Path<String>,
    AuthUser(user): AuthUser,
    Extension(accounts): Extension<AccountRepository>,
    Extension(database): Extension<Option<Database>>,
) -> Response {
    let Some(database) = database else {
        return unavailable();
    };
    let Ok(planet_id) = planet_id.parse() else {
        return not_found(NO_MOON);
    };
    match database
        .moon_of_planet_for_user(&user.user_id, planet_id)
        .await
    {
        Ok(Some(moon)) => {
            answer_moons(
                &accounts,
                database,
                &user.user_id,
                vec![moon],
                |mut moons| success(moons.pop()),
            )
            .await
        }
        Ok(None) => not_found(NO_MOON),
        Err(_) => unavailable(),
    }
}

async fn public_moon(
    Path(moon_id): Path<String>,
    AuthUser(user): AuthUser,
    Extension(accounts): Extension<AccountRepository>,
    Extension(database): Extension<Option<Database>>,
) -> Response {
    let Some(database) = database else {
        return unavailable();
    };
    let Ok(moon_id) = moon_id.parse() else {
        return not_found(NO_MOON);
    };
    match database.public_moon(&user.user_id, moon_id).await {
        Ok(Some(moon)) => success(PublicMoonPayload {
            id: moon.id,
            pictures: Pictures::new(&accounts, &Some(database))
                .public(&[Subject::moon(moon.visual_seed)])
                .await
                .pop(),
            name: moon.name,
            owner: moon.owner,
            galaxy: moon.galaxy,
            system: moon.system,
            position: moon.position,
            diameter: moon.diameter,
        }),
        Ok(None) => not_found(NO_MOON),
        Err(_) => unavailable(),
    }
}

/// MOO-045: the chance and the risk before the launch.
async fn destroy_chance(
    AuthUser(user): AuthUser,
    Extension(database): Extension<Option<Database>>,
    query: Result<Query<DestroyChanceQuery>, QueryRejection>,
) -> Response {
    let Ok(Query(query)) = query else {
        return bad_request("Galaxy, system, position and deathstars are required");
    };
    if query.deathstars < 1 {
        return bad_request("At least one deathstar is needed");
    }
    let Some(database) = database else {
        return unavailable();
    };
    let target = (query.galaxy, query.system, query.position);
    match database
        .moon_destruction_odds(&user.user_id, target, query.deathstars)
        .await
    {
        Ok(Some(odds)) => success(DestroyChancePayload {
            diameter: odds.diameter,
            deathstars: query.deathstars,
            destroy_chance_percent: odds.destroy_chance_percent,
            deathstar_loss_percent: odds.deathstar_loss_percent,
            notice: "The attempt follows a won battle, with the deathstars that survive it",
        }),
        Ok(None) => not_found("There is no moon at these coordinates"),
        Err(_) => unavailable(),
    }
}

async fn buildings(
    Path(moon_id): Path<String>,
    AuthUser(user): AuthUser,
    Extension(database): Extension<Option<Database>>,
) -> Response {
    let context = match load_context(database.as_ref(), &user.user_id, &moon_id).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    let Some(database) = database else {
        return unavailable();
    };
    let Ok(controls) = database
        .gameplay_building_controls(&user.user_id, "", Some(&moon_id))
        .await
    else {
        return unavailable();
    };
    success(
        moon_buildings()
            .map(|building| {
                let current_level = context.orders.building_level(building);
                let (quote, refusal) = match moon_building_quote(&user.user_id, &context, building)
                {
                    Ok(quote) => (Some(price(&quote)), None),
                    Err(refusal) => (None, Some(refusal)),
                };
                MoonBuildingPayload {
                    levels: context.levels(building),
                    demolition_enabled: controls.demolition_enabled,
                    demolition_busy: controls.demolition_busy(),
                    upgrade_busy: controls.upgrade_busy(building),
                    queue_limit: controls.queue_limit,
                    queue_bonus: controls.queue_bonus,
                    demolition_seconds: if controls.demolition_enabled && current_level > 0 {
                        platform_db::quotes::demolition_seconds(&context.orders, building)
                            .unwrap_or_default()
                    } else {
                        0
                    },
                    building_type: camel_case(building.key()),
                    name: rules_display_name(building.key()),
                    current_level,
                    next_level: context
                        .orders
                        .next_building_level(building)
                        .unwrap_or(current_level),
                    available: quote.is_some(),
                    quote,
                    unavailable_reason: refusal.as_ref().map(BuildingRefusal::reason),
                    refusal_code: refusal.as_ref().map(BuildingRefusal::code),
                    refusal_facts: refusal.as_ref().map(BuildingRefusal::facts),
                }
            })
            .collect::<Vec<_>>(),
    )
}

async fn build(
    Path(moon_id): Path<String>,
    AuthUser(user): AuthUser,
    Extension(database): Extension<Option<Database>>,
    payload: Result<Json<BuildRequest>, JsonRejection>,
) -> Response {
    let Ok(Json(input)) = payload else {
        return bad_request("Invalid build payload");
    };
    let Some(building) = Building::parse(&input.building_type)
        .ok()
        .filter(|building| moon_buildings().any(|allowed| allowed == *building))
    else {
        return bad_request("This building cannot stand on a moon");
    };
    let Some(database) = database else {
        return unavailable();
    };
    let command = match new_order(
        &database,
        &user.user_id,
        input.command_id.as_deref(),
        &["moon building", &moon_id, building.key()],
    )
    .await
    {
        Ok(command) => command,
        Err(response) => return response,
    };
    let context = match load_context(Some(&database), &user.user_id, &moon_id).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    let quote = match moon_building_quote(&user.user_id, &context, building) {
        Ok(quote) => quote,
        Err(refusal) => return refusal.response(),
    };
    let answer = |order| stored(order_payload(context.moon.id, order));
    match database
        .order_once(
            OrderPlace::MoonBuilding(&moon_id),
            &quote.input,
            command.as_ref(),
            &answer,
        )
        .await
    {
        Ok(order) => success(order),
        Err(error) => gameplay_error(
            map_order_error(error, &context.orders.planet, &quote.input),
            NO_MOON,
        ),
    }
}

async fn build_queue(
    Path(moon_id): Path<String>,
    AuthUser(user): AuthUser,
    Extension(database): Extension<Option<Database>>,
) -> Response {
    let Some(database) = database else {
        return unavailable();
    };
    let Ok(id) = moon_id.parse::<i32>() else {
        return not_found(NO_MOON);
    };
    match database
        .moon_build_queue_with_estimates(&user.user_id, id)
        .await
    {
        Ok(Some(orders)) => success(
            orders
                .into_iter()
                .map(|projected| {
                    let mut item = order_payload(id, projected.order);
                    item.resource_estimate = projected.estimate;
                    item
                })
                .collect::<Vec<_>>(),
        ),
        Ok(None) => not_found(NO_MOON),
        Err(_) => unavailable(),
    }
}

async fn cancel_building(
    Path((moon_id, order_id)): Path<(String, String)>,
    AuthUser(user): AuthUser,
    Extension(database): Extension<Option<Database>>,
) -> Response {
    cancel(
        database,
        GameplayCompletionKind::Building,
        &user.user_id,
        &moon_id,
        &order_id,
    )
    .await
}

async fn units(
    Path(moon_id): Path<String>,
    AuthUser(user): AuthUser,
    Extension(database): Extension<Option<Database>>,
) -> Response {
    let context = match load_context(database.as_ref(), &user.user_id, &moon_id).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    match unit_options(&context.orders) {
        Ok(options) => success(
            options
                .into_iter()
                .filter(|option| buildable_on_moon(option.unit))
                .map(|option| MoonUnitPayload {
                    limits: super::gameplay::UnitLimits::new(
                        &context.orders,
                        Some(option.build_time_seconds),
                    ),
                    ship_type: camel_case(option.unit.key()),
                    class: option.unit.class(),
                    max_per_moon: option.unit.spec().max_per_location,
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

async fn order_units(
    Path(moon_id): Path<String>,
    AuthUser(user): AuthUser,
    Extension(database): Extension<Option<Database>>,
    payload: Result<Json<UnitRequest>, JsonRejection>,
) -> Response {
    let Ok(Json(input)) = payload else {
        return bad_request("Invalid shipyard build payload");
    };
    let Some(unit) = parse_unit(&input.ship_type) else {
        return bad_request("Unit type not found");
    };
    if !buildable_on_moon(unit) {
        return bad_request("This unit cannot be built on a moon");
    }
    let Some(database) = database else {
        return unavailable();
    };
    let quantity = input.quantity.to_string();
    let command = match new_order(
        &database,
        &user.user_id,
        input.command_id.as_deref(),
        &["moon units", &moon_id, unit.key(), &quantity],
    )
    .await
    {
        Ok(command) => command,
        Err(response) => return response,
    };
    let context = match load_context(Some(&database), &user.user_id, &moon_id).await {
        Ok(context) => context,
        Err(response) => return response,
    };
    let quote = match unit_quote(&user.user_id, &context.orders, unit, input.quantity) {
        Ok(quote) => quote,
        Err(error) => return catalog_error(error),
    };
    let answer = |order| stored(order_payload(context.moon.id, order));
    match database
        .order_once(
            OrderPlace::MoonUnits(&moon_id),
            &quote.input,
            command.as_ref(),
            &answer,
        )
        .await
    {
        Ok(order) => success(order),
        Err(error) => gameplay_error(
            map_order_error(error, &context.orders.planet, &quote.input),
            NO_MOON,
        ),
    }
}

async fn unit_queue(
    Path(moon_id): Path<String>,
    AuthUser(user): AuthUser,
    Extension(database): Extension<Option<Database>>,
) -> Response {
    let Some(database) = database else {
        return unavailable();
    };
    let moon = match load_moon(&database, &user.user_id, &moon_id).await {
        Ok(moon) => moon,
        Err(response) => return response,
    };
    match database.moon_shipyard_queue(&user.user_id, &moon_id).await {
        Ok(orders) => queue_payload(moon.id, orders),
        Err(_) => unavailable(),
    }
}

async fn cancel_units(
    Path((moon_id, order_id)): Path<(String, String)>,
    AuthUser(user): AuthUser,
    Extension(database): Extension<Option<Database>>,
) -> Response {
    cancel(
        database,
        GameplayCompletionKind::Shipyard,
        &user.user_id,
        &moon_id,
        &order_id,
    )
    .await
}

async fn scan(
    Path(moon_id): Path<String>,
    AuthUser(user): AuthUser,
    Extension(database): Extension<Option<Database>>,
    payload: Result<Json<ScanRequest>, JsonRejection>,
) -> Response {
    let Ok(Json(input)) = payload else {
        return bad_request("Invalid scan payload");
    };
    let Some(database) = database else {
        return unavailable();
    };
    let Ok(moon_id) = moon_id.parse() else {
        return not_found(NO_MOON);
    };
    let target = (
        input.target_galaxy,
        input.target_system,
        input.target_position,
    );
    match database.phalanx_scan(&user.user_id, moon_id, target).await {
        Ok(scan) => success(ScanPayload {
            target: scan.target.into(),
            movements: scan
                .movements
                .into_iter()
                .map(|movement| MovementPayload {
                    mission: movement.mission_type,
                    returning: movement.returning,
                    origin: movement.origin.into(),
                    destination: movement.destination.into(),
                    arrives_at: movement.arrives_at,
                    returns_at: movement.returns_at,
                    speed: movement.fleet_speed,
                })
                .collect(),
            time_error_seconds: PHALANX_TIME_ERROR_SECONDS,
            deuterium_cost: scan.deuterium_cost,
            deuterium_left: scan.deuterium_left,
            next_scan_in_seconds: scan.next_scan_in_seconds,
        }),
        Err(error) => action_error(error),
    }
}

async fn scan_log(
    Path(moon_id): Path<String>,
    AuthUser(user): AuthUser,
    Extension(database): Extension<Option<Database>>,
) -> Response {
    let Some(database) = database else {
        return unavailable();
    };
    let Ok(moon_id) = moon_id.parse() else {
        return not_found(NO_MOON);
    };
    match database.phalanx_scans(&user.user_id, moon_id).await {
        Ok(Some(scans)) => success(
            scans
                .into_iter()
                .map(|scan| ScanRecordPayload {
                    target: scan.target.into(),
                    movements: scan.movements,
                    deuterium_cost: scan.deuterium_cost,
                    scanned_at: scan.scanned_at,
                })
                .collect::<Vec<_>>(),
        ),
        Ok(None) => not_found(NO_MOON),
        Err(_) => unavailable(),
    }
}

async fn jump(
    Path(moon_id): Path<String>,
    AuthUser(user): AuthUser,
    Extension(database): Extension<Option<Database>>,
    payload: Result<Json<JumpRequest>, JsonRejection>,
) -> Response {
    let Ok(Json(input)) = payload else {
        return bad_request("Invalid jump payload");
    };
    let Some(database) = database else {
        return unavailable();
    };
    let Ok(from_moon_id) = moon_id.parse() else {
        return not_found(NO_MOON);
    };
    match database
        .jump_ships(&user.user_id, from_moon_id, input.to_moon_id, &input.ships)
        .await
    {
        Ok(jump) => success(JumpPayload {
            from_moon_id,
            to_moon_id: input.to_moon_id,
            ships: api_keys(jump.ships),
            cooldown_seconds: jump.cooldown_seconds,
            notice: RESOURCES_STAY,
        }),
        Err(error) => action_error(error),
    }
}

async fn cancel(
    database: Option<Database>,
    kind: GameplayCompletionKind,
    user_id: &str,
    moon_id: &str,
    order_id: &str,
) -> Response {
    let Some(database) = database else {
        return unavailable();
    };
    match database
        .moon_cancel_order(kind, user_id, moon_id, order_id)
        .await
    {
        Ok(order) => success(CancelledOrderPayload::from(order)),
        Err(error) => gameplay_error(map_write_error(error), "Order not found"),
    }
}

async fn load_moon(database: &Database, user_id: &str, moon_id: &str) -> Result<MoonRow, Response> {
    let moon_id = moon_id.parse().map_err(|_| not_found(NO_MOON))?;
    database
        .moon_for_user(user_id, moon_id)
        .await
        .map_err(|_| unavailable())?
        .ok_or_else(|| not_found(NO_MOON))
}

async fn load_context(
    database: Option<&Database>,
    user_id: &str,
    moon_id: &str,
) -> Result<MoonOrderContext, Response> {
    database
        .ok_or_else(unavailable)?
        .moon_order_context(user_id, moon_id)
        .await
        .map_err(|_| unavailable())?
        .ok_or_else(|| not_found(NO_MOON))
}

fn moon_building_quote(
    user_id: &str,
    context: &MoonOrderContext,
    building: Building,
) -> Result<CanonicalQuote, BuildingRefusal> {
    match context.building_refusal(building) {
        Some(refusal) => Err(BuildingRefusal::Moon(refusal)),
        None => building_quote(user_id, &context.orders, building).map_err(BuildingRefusal::Rules),
    }
}

fn price(quote: &CanonicalQuote) -> PricePayload {
    PricePayload {
        metal: quote.input.metal_cost,
        crystal: quote.input.crystal_cost,
        deuterium: quote.input.deuterium_cost,
        time_seconds: quote.input.duration_seconds,
    }
}

fn queue_payload(moon_id: i32, orders: Vec<platform_db::GameplayQueueRow>) -> Response {
    success(
        orders
            .into_iter()
            .map(|order| order_payload(moon_id, order))
            .collect::<Vec<_>>(),
    )
}

fn order_payload(moon_id: i32, order: platform_db::GameplayQueueRow) -> MoonOrderPayload {
    MoonOrderPayload {
        resource_estimate: None,
        order_id: order.id,
        moon_id,
        item_type: camel_case(&order.item_type),
        level_target: order.target_level,
        is_demolition: order.is_demolition,
        quantity: order.quantity,
        delivered: order.delivered,
        finishes_in_seconds: order.finishes_in_seconds,
        next_unit_in_seconds: order.next_unit_in_seconds,
        status: order.status,
    }
}

async fn moon_payloads(
    pictures: &Pictures,
    moons: Vec<MoonRow>,
    debris: &HashMap<i32, HomeDebris>,
) -> Vec<MoonPayload> {
    let places = moons
        .iter()
        .map(|moon| {
            (
                Subject::moon_of(&moon.planet_archetype, moon.visual_seed),
                moon_development(moon.fields.used),
            )
        })
        .collect::<Vec<_>>();
    let pictures = pictures.own(&places).await;
    moons
        .into_iter()
        .zip(pictures)
        .map(|(moon, pictures)| {
            let here = debris.get(&moon.planet_id).map(DebrisPayload::from);
            moon_payload(moon, pictures, here)
        })
        .collect()
}

fn moon_payload(
    moon: MoonRow,
    pictures: OwnPictures,
    debris: Option<DebrisPayload>,
) -> MoonPayload {
    let has_jump_gate = moon.jump_ready_in_seconds.is_some();
    MoonPayload {
        id: moon.id,
        pictures,
        planet_id: moon.planet_id,
        name: moon.name,
        galaxy: moon.galaxy,
        system: moon.system,
        position: moon.position,
        diameter: moon.diameter,
        fields_used: moon.fields.used,
        fields_max: moon.fields.total,
        metal: moon.metal,
        crystal: moon.crystal,
        deuterium: moon.deuterium,
        buildings: api_keys(moon.buildings),
        ships: api_keys(moon.ships),
        defences: api_keys(moon.defences),
        debris,
        has_jump_gate,
        phalanx_ready_in_seconds: moon.scan_ready_in_seconds,
        jump_gate_ready_in_seconds: moon.jump_ready_in_seconds,
        jump_gate_notice: has_jump_gate.then_some(RESOURCES_STAY),
    }
}

fn api_keys<T>(entries: BTreeMap<String, T>) -> BTreeMap<String, T> {
    entries
        .into_iter()
        .map(|(key, value)| (camel_case(&key), value))
        .collect()
}

fn action_error(error: MoonActionError) -> Response {
    match error {
        MoonActionError::NotFound => not_found(NO_MOON),
        MoonActionError::Invalid(message) => bad_request(&message),
        MoonActionError::Conflict(message) => conflict(&message),
        MoonActionError::Waiting { reason, seconds } => (
            StatusCode::TOO_MANY_REQUESTS,
            [(header::RETRY_AFTER, seconds.to_string())],
            Json(crate::refusals::body(&format!(
                "{reason}. Try again in {seconds} seconds"
            ))),
        )
            .into_response(),
        MoonActionError::Database(_) => unavailable(),
    }
}

fn gameplay_error(error: GatewayGameplayError, not_found_message: &str) -> Response {
    match error {
        GatewayGameplayError::BadRequest(message) => bad_request(&message),
        GatewayGameplayError::NotFound => not_found(not_found_message),
        GatewayGameplayError::Conflict(message) => conflict(&message),
        GatewayGameplayError::Unavailable => unavailable(),
    }
}

fn unavailable() -> Response {
    service_unavailable("Gameplay repository is unavailable")
}
