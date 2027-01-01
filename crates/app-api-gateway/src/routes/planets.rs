use std::collections::BTreeMap;

use axum::extract::{rejection::JsonRejection, Path};
use axum::response::Response;
use axum::routing::{get, post};
use axum::{Extension, Json, Router};
use game_economy::Building;
use game_planet_visuals::GLOBE_RENDERER_VERSION;
use platform_db::{
    rules_display_name, Database, GameplayCompletionKind, GameplayOrderContext, GameplayPlanetRow,
    GameplayQueueRow, GameplayResourceProjectionRow, HomeDebris, HomeScenes, OrderPlace,
    ResourceForecast,
};
use serde::{Deserialize, Serialize};

use super::gameplay::{
    building_quote, camel_case, catalog_error, map_order_error, map_write_error, new_order,
    parse_building, planet_buildings, stored, CancelledOrderPayload, CanonicalQuote,
    GatewayGameplayError,
};
use super::planet_images::{planet_development, OwnPictures, Pictures, Subject};
use crate::accounts::AccountRepository;
use crate::auth_guard::AuthUser;
use crate::authorization::{rule, ActorPolicy, RouteAuthorization};
use crate::response::{bad_request, conflict, not_found, service_unavailable, success};

/// Changes whenever the renderer draws the same seed differently, so that no
/// cached picture outlives it.
fn planet_visual_version() -> String {
    format!("game-planet-visuals@0.1.0+globe.{GLOBE_RENDERER_VERSION}")
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct PlanetPayload {
    id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    resources: Option<PlanetResources>,
    #[serde(skip_serializing_if = "Option::is_none")]
    latest_battle_at: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    account_dark_matter: Option<i64>,
    name: String,
    galaxy: i32,
    system: i32,
    position: i32,
    metal: i64,
    crystal: i64,
    deuterium: i64,
    #[serde(flatten)]
    pictures: OwnPictures,
    visual_version: String,
    /// Family and kind of the picture, as `game-planet-visuals` names them.
    planet_type: String,
    visual_archetype: String,
    fields_used: i32,
    fields_max: i32,
    temperature_min: i32,
    temperature_max: i32,
    satellite_output: i64,
    crawler_capacity: i64,
    crawler_energy: i64,
    crawler_bonus: i64,
    /// In kilometres.
    diameter: i32,
    /// What stands on the planet, without its moon. For the owner only: others
    /// learn it by espionage.
    buildings: BTreeMap<String, i32>,
    ships: BTreeMap<String, i64>,
    defences: BTreeMap<String, i64>,
    missiles: BTreeMap<String, i64>,
    /// Around the planet and its moon. `null` without any.
    debris: Option<DebrisPayload>,
}

/// As the galaxy shows it to everybody.
#[derive(Debug, Serialize, Clone, Copy)]
pub(super) struct DebrisPayload {
    metal: i64,
    crystal: i64,
    deuterium: i64,
}

impl From<&HomeDebris> for DebrisPayload {
    fn from(debris: &HomeDebris) -> Self {
        Self {
            metal: debris.metal,
            crystal: debris.crystal,
            deuterium: debris.deuterium,
        }
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct PlanetResources {
    planet_id: String,
    production_per_hour: ResourceTriplet,
    production_breakdown: ProductionBreakdown,
    storage_cap: ResourceTriplet,
    energy: EnergyBreakdown,
    production_factor: f64,
    /// An hour, for want of energy. Whole numbers.
    lost_to_energy: ResourceTriplet,
    fusion_online: bool,
    on_vacation: bool,
    /// One attack takes at most this share of each resource, in percent.
    raid_percent: Option<f64>,
    /// Unrounded, for the waiting times on the pages.
    forecast: ResourceForecast,
}

#[derive(Debug, Serialize)]
struct ResourceTriplet {
    metal: i64,
    crystal: i64,
    deuterium: i64,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ProductionBreakdown {
    /// Included in the totals; needs no mine and no energy.
    base_metal_per_hour: i64,
    base_crystal_per_hour: i64,
    deuterium_gross_per_hour: i64,
    fusion_fuel_per_hour: i64,
}

#[derive(Debug, Serialize)]
struct EnergyBreakdown {
    supply: i64,
    sources: platform_db::GameplayEnergySources,
    demand: i64,
    net: i64,
}

#[derive(Debug, Deserialize)]
struct RenamePlanetRequest {
    name: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct RenamePlanetPayload {
    planet_id: String,
    old_name: String,
    new_name: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct BuildPlanetRequest {
    #[serde(alias = "building_type")]
    building_type: String,
    /// The same order sent again with the same key is carried out once.
    #[serde(default)]
    command_id: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct BuildPlanetResponse {
    queue_id: String,
    planet_id: String,
    building_type: String,
    is_demolition: bool,
    level_target: i32,
    finishes_in_seconds: i64,
    queued: bool,
    /// `queued` if construction started and was paid. A `waiting` order is paid
    /// when it starts, and dropped if the planet cannot pay then.
    status: String,
}

#[derive(Debug, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct BuildingQuotePayload {
    planet_id: String,
    building_type: String,
    name: String,
    current_level: i32,
    next_level: i32,
    metal: i64,
    crystal: i64,
    deuterium: i64,
    energy_required: i64,
    time_seconds: i64,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct BuildingCatalogItem {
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
    quote: Option<BuildingQuotePayload>,
    #[serde(skip_serializing_if = "Option::is_none")]
    unavailable_reason: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ConstructionQueuePayload {
    resource_estimate: Option<platform_db::QueueResourceEstimate>,
    queue_id: String,
    planet_id: String,
    building_type: String,
    name: String,
    is_demolition: bool,
    level_target: i32,
    finishes_in_seconds: i64,
    status: String,
}

/// Ships a space dock saved from the last battles.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct SpaceDockPayload {
    planet_id: String,
    level: i32,
    ships: BTreeMap<String, i64>,
    /// When the first of them are lost.
    expires_in_seconds: Option<i64>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ClaimedShipsPayload {
    planet_id: String,
    ships: BTreeMap<String, i64>,
}

pub const POLICIES: &[RouteAuthorization] = &[
    rule!("GET", "/api/planets", ActorPolicy::Player),
    rule!("GET", "/api/planets/:planet_id", ActorPolicy::Player),
    rule!("GET", "/api/planets/:planet_id/scrap", ActorPolicy::Player),
    rule!(
        "POST",
        "/api/planets/:planet_id/scrap/quote",
        ActorPolicy::Player
    ),
    rule!("POST", "/api/planets/:planet_id/scrap", ActorPolicy::Player),
    rule!(
        "POST",
        "/api/planets/:planet_id/demolish",
        ActorPolicy::Player
    ),
    rule!("POST", "/api/planets/:planet_id/build", ActorPolicy::Player),
    rule!(
        "GET",
        "/api/planets/:planet_id/buildings",
        ActorPolicy::Player
    ),
    rule!(
        "POST",
        "/api/planets/:planet_id/build-quote",
        ActorPolicy::Player
    ),
    rule!(
        "GET",
        "/api/planets/:planet_id/build-queue",
        ActorPolicy::Player
    ),
    rule!(
        "POST",
        "/api/planets/:planet_id/build-queue/:order_id/cancel",
        ActorPolicy::Player
    ),
    rule!(
        "POST",
        "/api/planets/:planet_id/rename",
        ActorPolicy::Player
    ),
    rule!("GET", "/api/planets/:planet_id/energy", ActorPolicy::Player),
    rule!(
        "GET",
        "/api/planets/:planet_id/production-settings",
        ActorPolicy::Player
    ),
    rule!(
        "POST",
        "/api/planets/:planet_id/production-settings",
        ActorPolicy::Player
    ),
    rule!(
        "POST",
        "/api/planets/:planet_id/production-preview",
        ActorPolicy::Player
    ),
    rule!(
        "GET",
        "/api/planets/:planet_id/resources",
        ActorPolicy::Player
    ),
    rule!(
        "GET",
        "/api/planets/:planet_id/space-dock",
        ActorPolicy::Player
    ),
    rule!(
        "POST",
        "/api/planets/:planet_id/space-dock/claim",
        ActorPolicy::Player
    ),
];

pub fn router() -> Router {
    Router::new()
        .route("/api/planets", get(list_planets_handler))
        .route("/api/planets/:planet_id", get(get_planet_handler))
        .route(
            "/api/planets/:planet_id/resources",
            get(get_planet_resources_handler),
        )
        .route(
            "/api/planets/:planet_id/production-settings",
            get(production_settings).post(set_production_settings),
        )
        .route(
            "/api/planets/:planet_id/production-preview",
            post(preview_production),
        )
        .route(
            "/api/planets/:planet_id/buildings",
            get(get_building_catalog_handler),
        )
        .route("/api/planets/:planet_id/energy", get(get_energy_handler))
        .route(
            "/api/planets/:planet_id/build-quote",
            post(get_building_quote_handler),
        )
        .route(
            "/api/planets/:planet_id/build-queue",
            get(get_construction_queue_handler),
        )
        .route(
            "/api/planets/:planet_id/build-queue/:order_id/cancel",
            post(cancel_construction_handler),
        )
        .route(
            "/api/planets/:planet_id/rename",
            post(rename_planet_handler),
        )
        .route(
            "/api/planets/:planet_id/demolish",
            post(super::gameplay::demolish::<false>),
        )
        .route(
            "/api/planets/:planet_id/scrap",
            get(super::gameplay::scrap_rate).post(super::gameplay::scrap::<true>),
        )
        .route(
            "/api/planets/:planet_id/scrap/quote",
            post(super::gameplay::scrap::<false>),
        )
        .route("/api/planets/:planet_id/build", post(build_planet_handler))
        .route(
            "/api/planets/:planet_id/space-dock",
            get(space_dock_handler),
        )
        .route(
            "/api/planets/:planet_id/space-dock/claim",
            post(claim_dock_ships_handler),
        )
}

async fn list_planets_handler(
    AuthUser(user): AuthUser,
    Extension(accounts): Extension<AccountRepository>,
    Extension(database): Extension<Option<Database>>,
) -> Response {
    let Some(database) = database else {
        return repository_unavailable();
    };
    match database
        .gameplay_planets_with_resources(&user.user_id)
        .await
    {
        Ok(mut read) => {
            // After the production is settled, and in no transaction with it.
            let Ok(debris) = database.home_scenes(&user.user_id, true).await else {
                return repository_unavailable();
            };
            let pictures = Pictures::new(&accounts, &Some(database));
            let mut planets = planet_payloads(&pictures, read.planets, &debris).await;
            for planet in &mut planets {
                planet.resources = read
                    .resources
                    .remove(&planet.id)
                    .map(|p| planet_resources(planet.id.clone(), p));
                planet.account_dark_matter = Some(read.dark_matter);
            }
            success(planets)
        }
        Err(_) => repository_unavailable(),
    }
}

async fn get_planet_handler(
    Path(planet_id): Path<String>,
    AuthUser(user): AuthUser,
    Extension(accounts): Extension<AccountRepository>,
    Extension(database): Extension<Option<Database>>,
) -> Response {
    let Some(database) = database else {
        return repository_unavailable();
    };
    match database
        .gameplay_planet_for_user(&user.user_id, &planet_id)
        .await
    {
        Ok(Some(planet)) => {
            let Ok(debris) = database.home_scenes(&user.user_id, true).await else {
                return repository_unavailable();
            };
            let pictures = Pictures::new(&accounts, &Some(database));
            success(
                planet_payloads(&pictures, vec![planet], &debris)
                    .await
                    .pop(),
            )
        }
        Ok(None) => not_found("Planet not found"),
        Err(_) => repository_unavailable(),
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ProductionRates {
    metal_mine: i32,
    crystal_mine: i32,
    deuterium_synthesizer: i32,
    solar_plant: i32,
    fusion_reactor: i32,
    solar_satellite: i32,
}

impl ProductionRates {
    fn named(self) -> BTreeMap<String, i32> {
        BTreeMap::from([
            ("metal_mine".into(), self.metal_mine),
            ("crystal_mine".into(), self.crystal_mine),
            ("deuterium_synthesizer".into(), self.deuterium_synthesizer),
            ("solar_plant".into(), self.solar_plant),
            ("fusion_reactor".into(), self.fusion_reactor),
            ("solar_satellite".into(), self.solar_satellite),
        ])
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ProductionSettings {
    command_id: String,
    #[serde(flatten)]
    rates: ProductionRates,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ProductionPreview {
    auto_balance: bool,
    #[serde(flatten)]
    rates: ProductionRates,
}

fn production_error(error: GatewayGameplayError) -> Response {
    match error {
        GatewayGameplayError::BadRequest(message) => bad_request(&message),
        GatewayGameplayError::NotFound => not_found("Planet not found"),
        GatewayGameplayError::Conflict(message) => conflict(&message),
        GatewayGameplayError::Unavailable => repository_unavailable(),
    }
}

fn production_rates(rates: BTreeMap<String, i32>) -> BTreeMap<String, i32> {
    rates
        .into_iter()
        .map(|(key, value)| (camel_case(&key), value))
        .collect()
}

async fn preview_production(
    Path(planet_id): Path<String>,
    AuthUser(user): AuthUser,
    Extension(database): Extension<Option<Database>>,
    payload: Result<Json<ProductionPreview>, JsonRejection>,
) -> Response {
    let Ok(Json(input)) = payload else {
        return bad_request("Invalid production settings");
    };
    let Some(db) = database else {
        return repository_unavailable();
    };
    match db
        .gameplay_preview_production_percentages(
            &user.user_id,
            &planet_id,
            &input.rates.named(),
            input.auto_balance,
        )
        .await
    {
        Ok(projection) => success(serde_json::json!({
            "settings": production_rates(projection.percentages),
            "energy": EnergyBreakdown {
                supply: projection.energy_supply,
                sources: projection.energy_sources,
                demand: projection.energy_demand,
                net: projection.energy_net,
            },
            "productionPerHour": ResourceTriplet {
                metal: projection.metal_per_hour,
                crystal: projection.crystal_per_hour,
                deuterium: projection.deuterium_per_hour,
            }
        })),
        Err(error) => production_error(map_write_error(error)),
    }
}

async fn production_settings(
    Path(planet_id): Path<String>,
    AuthUser(user): AuthUser,
    Extension(database): Extension<Option<Database>>,
) -> Response {
    let Some(database) = database else {
        return repository_unavailable();
    };
    match database
        .gameplay_resource_projection_for_user(&user.user_id, &planet_id)
        .await
    {
        Ok(Some(projection)) => success(production_rates(projection.percentages)),
        Ok(None) => not_found("Planet not found"),
        Err(_) => repository_unavailable(),
    }
}

async fn set_production_settings(
    Path(planet_id): Path<String>,
    user: AuthUser,
    Extension(database): Extension<Option<Database>>,
    payload: Result<Json<ProductionSettings>, JsonRejection>,
) -> Response {
    let Ok(Json(input)) = payload else {
        return bad_request("Invalid production settings");
    };
    let Some(db) = database.as_ref() else {
        return repository_unavailable();
    };
    let percentages = input.rates.named();
    match db
        .gameplay_set_production_percentages(
            &user.0.user_id,
            &planet_id,
            &percentages,
            &input.command_id,
        )
        .await
        .map_err(map_write_error)
    {
        Ok(()) => production_settings(Path(planet_id), user, Extension(database)).await,
        Err(error) => production_error(error),
    }
}

async fn get_planet_resources_handler(
    Path(planet_id): Path<String>,
    AuthUser(user): AuthUser,
    Extension(database): Extension<Option<Database>>,
) -> Response {
    let Some(database) = database else {
        return repository_unavailable();
    };
    let projection = match database
        .gameplay_resource_projection_for_user(&user.user_id, &planet_id)
        .await
    {
        Ok(Some(projection)) => projection,
        Ok(None) => return not_found("Planet not found"),
        Err(_) => return repository_unavailable(),
    };
    success(planet_resources(planet_id, projection))
}

fn planet_resources(
    planet_id: String,
    projection: GameplayResourceProjectionRow,
) -> PlanetResources {
    PlanetResources {
        planet_id,
        production_per_hour: ResourceTriplet {
            metal: projection.metal_per_hour,
            crystal: projection.crystal_per_hour,
            deuterium: projection.deuterium_per_hour,
        },
        production_breakdown: ProductionBreakdown {
            base_metal_per_hour: projection.base_metal_per_hour,
            base_crystal_per_hour: projection.base_crystal_per_hour,
            deuterium_gross_per_hour: projection.deuterium_gross_per_hour,
            fusion_fuel_per_hour: projection.fusion_fuel_per_hour,
        },
        storage_cap: ResourceTriplet {
            metal: projection.metal_storage,
            crystal: projection.crystal_storage,
            deuterium: projection.deuterium_storage,
        },
        energy: EnergyBreakdown {
            supply: projection.energy_supply,
            sources: projection.energy_sources,
            demand: projection.energy_demand,
            net: projection.energy_net,
        },
        production_factor: projection.production_factor,
        lost_to_energy: ResourceTriplet {
            metal: projection.lost_to_energy.metal.round() as i64,
            crystal: projection.lost_to_energy.crystal.round() as i64,
            deuterium: projection.lost_to_energy.deuterium.round() as i64,
        },
        fusion_online: projection.fusion_online,
        on_vacation: projection.on_vacation,
        raid_percent: projection.loot_fraction.map(|share| share * 100.0),
        forecast: projection.forecast,
    }
}

async fn rename_planet_handler(
    Path(planet_id): Path<String>,
    AuthUser(user): AuthUser,
    Extension(database): Extension<Option<Database>>,
    payload: Result<Json<RenamePlanetRequest>, JsonRejection>,
) -> Response {
    let Json(input) = match payload {
        Ok(value) => value,
        Err(_) => return bad_request("Invalid rename payload"),
    };
    let Some(database) = database else {
        return repository_unavailable();
    };
    match database
        .gameplay_rename_planet(&user.user_id, &planet_id, &input.name)
        .await
    {
        Ok((old_name, new_name)) => success(RenamePlanetPayload {
            planet_id,
            old_name,
            new_name,
        }),
        Err(error) => gameplay_error(map_write_error(error), "Planet not found"),
    }
}

async fn get_building_catalog_handler(
    Path(planet_id): Path<String>,
    AuthUser(user): AuthUser,
    Extension(database): Extension<Option<Database>>,
) -> Response {
    let Some(database) = database else {
        return repository_unavailable();
    };
    let catalog_context = match database
        .gameplay_building_context(&user.user_id, &planet_id)
        .await
    {
        Ok(Some(c)) => c,
        Ok(None) => return not_found("Planet not found"),
        Err(_) => return repository_unavailable(),
    };
    let context = &catalog_context.orders;
    let Ok(controls) = database
        .gameplay_building_controls(&user.user_id, &planet_id, None)
        .await
    else {
        return repository_unavailable();
    };
    let catalog = planet_buildings()
        .map(|building| {
            let current_level = context.building_level(building);
            let next_level = context
                .next_building_level(building)
                .unwrap_or(current_level);
            match building_quote(&user.user_id, context, building) {
                Ok(quote) => BuildingCatalogItem {
                    levels: catalog_context.levels(building),
                    demolition_enabled: controls.demolition_enabled,
                    demolition_busy: controls.demolition_busy(),
                    upgrade_busy: controls.upgrade_busy(building),
                    queue_limit: controls.queue_limit,
                    queue_bonus: controls.queue_bonus,
                    demolition_seconds: if controls.demolition_enabled && current_level > 0 {
                        platform_db::quotes::demolition_seconds(context, building)
                            .unwrap_or_default()
                    } else {
                        0
                    },
                    building_type: camel_case(building.key()),
                    name: rules_display_name(building.key()),
                    current_level,
                    next_level,
                    available: true,
                    quote: Some(building_quote_payload(context, building, &quote)),
                    unavailable_reason: None,
                },
                Err(error) => BuildingCatalogItem {
                    levels: catalog_context.levels(building),
                    demolition_enabled: controls.demolition_enabled,
                    demolition_busy: controls.demolition_busy(),
                    upgrade_busy: controls.upgrade_busy(building),
                    queue_limit: controls.queue_limit,
                    queue_bonus: controls.queue_bonus,
                    demolition_seconds: if controls.demolition_enabled && current_level > 0 {
                        platform_db::quotes::demolition_seconds(context, building)
                            .unwrap_or_default()
                    } else {
                        0
                    },
                    building_type: camel_case(building.key()),
                    name: rules_display_name(building.key()),
                    current_level,
                    next_level,
                    available: false,
                    quote: None,
                    unavailable_reason: Some(error.to_string()),
                },
            }
        })
        .collect::<Vec<_>>();
    success(catalog)
}

/// What missing energy costs, what the next levels change, and the ways out.
async fn get_energy_handler(
    Path(planet_id): Path<String>,
    AuthUser(user): AuthUser,
    Extension(database): Extension<Option<Database>>,
) -> Response {
    let Some(database) = database else {
        return repository_unavailable();
    };
    let context = match building_state(&database, &user.user_id, &planet_id).await {
        Ok(state) => state,
        Err(response) => return response,
    };
    match database
        .gameplay_energy_outlook(&user.user_id, &context)
        .await
    {
        Ok(Some(outlook)) => success(outlook),
        Ok(None) => not_found("Planet not found"),
        Err(_) => repository_unavailable(),
    }
}

async fn get_building_quote_handler(
    Path(planet_id): Path<String>,
    AuthUser(user): AuthUser,
    Extension(database): Extension<Option<Database>>,
    payload: Result<Json<BuildPlanetRequest>, JsonRejection>,
) -> Response {
    let Json(input) = match payload {
        Ok(value) => value,
        Err(_) => return bad_request("Invalid build quote payload"),
    };
    let Some(building) = parse_building(&input.building_type) else {
        return bad_request("Building type not found");
    };
    let Some(database) = database else {
        return repository_unavailable();
    };
    let context = match building_state(&database, &user.user_id, &planet_id).await {
        Ok(state) => state,
        Err(response) => return response,
    };
    match building_quote(&user.user_id, &context, building) {
        Ok(quote) => success(building_quote_payload(&context, building, &quote)),
        Err(error) => catalog_error(error),
    }
}

async fn get_construction_queue_handler(
    Path(planet_id): Path<String>,
    AuthUser(user): AuthUser,
    Extension(database): Extension<Option<Database>>,
) -> Response {
    let Some(database) = database else {
        return repository_unavailable();
    };
    let queue = match database
        .planet_build_queue_with_estimates(&user.user_id, &planet_id)
        .await
    {
        Ok(Some(queue)) => queue,
        Ok(None) => return not_found("Planet not found"),
        Err(_) => return repository_unavailable(),
    };
    success(
        queue
            .into_iter()
            .map(|projected| {
                let item = projected.order;
                let building = parse_building(&item.item_type);
                ConstructionQueuePayload {
                    resource_estimate: projected.estimate,
                    queue_id: item.id,
                    planet_id: item.planet_id,
                    building_type: building
                        .map(|building| camel_case(building.key()))
                        .unwrap_or_else(|| item.item_type.clone()),
                    name: building
                        .map(|building| rules_display_name(building.key()))
                        .unwrap_or_else(|| "Unknown building".to_string()),
                    is_demolition: item.is_demolition,
                    level_target: item.target_level.unwrap_or_default(),
                    finishes_in_seconds: item.finishes_in_seconds,
                    status: item.status,
                }
            })
            .collect::<Vec<_>>(),
    )
}

async fn build_planet_handler(
    Path(planet_id): Path<String>,
    AuthUser(user): AuthUser,
    Extension(database): Extension<Option<Database>>,
    payload: Result<Json<BuildPlanetRequest>, JsonRejection>,
) -> Response {
    let Json(input) = match payload {
        Ok(value) => value,
        Err(_) => return bad_request("Invalid build payload"),
    };
    if input.building_type.trim().is_empty() {
        return bad_request("Building type is required");
    }
    let Some(building) = parse_building(&input.building_type) else {
        return bad_request("Building type not found");
    };
    let Some(database) = database else {
        return repository_unavailable();
    };
    let order = ["building", &planet_id, building.key()];
    let command = match new_order(
        &database,
        &user.user_id,
        input.command_id.as_deref(),
        &order,
    )
    .await
    {
        Ok(command) => command,
        Err(response) => return response,
    };
    let context = match building_state(&database, &user.user_id, &planet_id).await {
        Ok(state) => state,
        Err(response) => return response,
    };
    let quote = match building_quote(&user.user_id, &context, building) {
        Ok(quote) => quote,
        Err(error) => return catalog_error(error),
    };
    let answer = |item: GameplayQueueRow| {
        stored(BuildPlanetResponse {
            queue_id: item.id,
            planet_id: item.planet_id,
            building_type: quote.api_id.to_string(),
            is_demolition: item.is_demolition,
            level_target: item.target_level.unwrap_or_default(),
            finishes_in_seconds: item.finishes_in_seconds,
            queued: true,
            status: item.status,
        })
    };
    match database
        .order_once(
            OrderPlace::Building,
            &quote.input,
            command.as_ref(),
            &answer,
        )
        .await
    {
        Ok(order) => success(order),
        Err(error) => gameplay_error(
            map_order_error(error, &context.planet, &quote.input),
            "Planet not found",
        ),
    }
}

async fn cancel_construction_handler(
    Path((planet_id, order_id)): Path<(String, String)>,
    AuthUser(user): AuthUser,
    Extension(database): Extension<Option<Database>>,
) -> Response {
    let Some(database) = database else {
        return repository_unavailable();
    };
    match database
        .gameplay_cancel_order(
            GameplayCompletionKind::Building,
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

async fn space_dock_handler(
    Path(planet_id): Path<String>,
    AuthUser(user): AuthUser,
    Extension(database): Extension<Option<Database>>,
) -> Response {
    let Some(database) = database else {
        return repository_unavailable();
    };
    match database
        .gameplay_space_dock(&user.user_id, &planet_id)
        .await
    {
        Ok(dock) => success(SpaceDockPayload {
            planet_id,
            level: dock.level,
            ships: api_unit_keys(dock.ships),
            expires_in_seconds: dock.expires_in_seconds,
        }),
        Err(error) => gameplay_error(map_write_error(error), "Planet not found"),
    }
}

async fn claim_dock_ships_handler(
    Path(planet_id): Path<String>,
    AuthUser(user): AuthUser,
    Extension(database): Extension<Option<Database>>,
) -> Response {
    let Some(database) = database else {
        return repository_unavailable();
    };
    match database
        .gameplay_claim_dock_ships(&user.user_id, &planet_id)
        .await
    {
        Ok(ships) => success(ClaimedShipsPayload {
            planet_id,
            ships: api_unit_keys(ships),
        }),
        Err(error) => gameplay_error(map_write_error(error), "Planet not found"),
    }
}

fn api_unit_keys(units: BTreeMap<String, i64>) -> BTreeMap<String, i64> {
    units
        .into_iter()
        .map(|(key, count)| (camel_case(&key).to_string(), count))
        .collect()
}

async fn planet_payloads(
    pictures: &Pictures,
    planets: Vec<GameplayPlanetRow>,
    scenes: &HomeScenes,
) -> Vec<PlanetPayload> {
    let places = planets
        .iter()
        .map(|planet| {
            (
                Subject::planet(&planet.visual_archetype, planet.visual_seed),
                planet_development(planet.used_fields()),
            )
        })
        .collect::<Vec<_>>();
    let pictures = pictures.own(&places).await;
    planets
        .into_iter()
        .zip(pictures)
        .map(|(planet, pictures)| {
            let id = planet.id.parse::<i32>().ok();
            let here = id
                .and_then(|id| scenes.debris.get(&id))
                .map(DebrisPayload::from);
            let mut payload = planet_payload(planet, pictures, here);
            payload.latest_battle_at = id.and_then(|id| scenes.latest_battle_at.get(&id).copied());
            payload
        })
        .collect()
}

fn planet_payload(
    planet: GameplayPlanetRow,
    pictures: OwnPictures,
    debris: Option<DebrisPayload>,
) -> PlanetPayload {
    let (fields_used, fields_max) = (planet.used_fields(), planet.total_fields());
    PlanetPayload {
        resources: None,
        latest_battle_at: None,
        account_dark_matter: None,
        id: planet.id,
        name: planet.name,
        galaxy: planet.galaxy,
        system: planet.system,
        position: planet.position,
        metal: planet.metal,
        crystal: planet.crystal,
        deuterium: planet.deuterium,
        pictures,
        visual_version: planet_visual_version(),
        planet_type: planet.planet_type,
        visual_archetype: planet.visual_archetype,
        fields_used,
        fields_max,
        temperature_min: planet.temperature_min,
        temperature_max: planet.temperature,
        satellite_output: game_economy::solar_satellite_energy_in_range(
            1,
            planet.temperature_min,
            planet.temperature,
        ) as i64,
        crawler_capacity: game_economy::active_excavators(
            i64::MAX,
            planet
                .buildings
                .get("metal_mine")
                .copied()
                .unwrap_or_default(),
            planet
                .buildings
                .get("crystal_mine")
                .copied()
                .unwrap_or_default(),
            planet
                .buildings
                .get("deuterium_synthesizer")
                .copied()
                .unwrap_or_default(),
        ),
        crawler_energy: game_economy::EXCAVATOR_ENERGY,
        crawler_bonus: game_economy::EXCAVATOR_BONUS_PERCENT,
        diameter: planet.diameter,
        buildings: planet
            .buildings
            .iter()
            .filter(|(_, level)| **level > 0)
            .map(|(key, level)| (camel_case(key), *level))
            .collect(),
        ships: api_unit_keys(planet.ships),
        defences: api_unit_keys(planet.defences),
        missiles: api_unit_keys(planet.missiles),
        debris,
    }
}

async fn building_state(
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

fn building_quote_payload(
    context: &GameplayOrderContext,
    building: Building,
    quote: &CanonicalQuote,
) -> BuildingQuotePayload {
    BuildingQuotePayload {
        planet_id: context.planet.id.clone(),
        building_type: quote.api_id.to_string(),
        name: rules_display_name(building.key()),
        current_level: context.building_level(building),
        next_level: quote.input.target_level.unwrap_or_default(),
        metal: quote.input.metal_cost,
        crystal: quote.input.crystal_cost,
        deuterium: quote.input.deuterium_cost,
        energy_required: quote.input.energy_required,
        time_seconds: quote.input.duration_seconds,
    }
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
